// SPDX-License-Identifier: MIT OR Apache-2.0

//! Keeps a torrent's trackers told what it is doing, from `started` through `completed` to
//! `stopped`, and passes on the peers they name. Those of a private torrent are told one at a
//! time (BEP 12), as they usually share one account, which would count our traffic once for each.

use std::net::SocketAddr;
use std::sync::{Arc, PoisonError, Weak};
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use torrentplayer_net::Policy;
use url::Url;

use crate::torrent::{Shared, SwarmConfig};
use crate::{http_tracker, udp_tracker};

/// Re-announce interval bounds, whatever the tracker asks for.
pub(crate) const MIN_INTERVAL: Duration = Duration::from_secs(60);
pub(crate) const MAX_INTERVAL: Duration = Duration::from_secs(2 * 60 * 60);
/// Waits after failed announces: the first, doubling up to the last.
const RETRY_FIRST: Duration = Duration::from_secs(10);
const RETRY_LAST: Duration = Duration::from_secs(10 * 60);
/// How long a tracker gets to hear that the torrent stopped.
const GOODBYE_TIMEOUT: Duration = Duration::from_secs(3);

/// What an announce is about. The values are BEP 15's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackerEvent {
    /// A regular update.
    None = 0,
    /// The last missing piece arrived in this session.
    Completed = 1,
    /// The first announce of a session.
    Started = 2,
    /// The torrent leaves the swarm.
    Stopped = 3,
}

/// What to announce.
#[derive(Debug, Clone, Copy)]
pub struct AnnounceRequest {
    /// The torrent's info hash.
    pub info_hash: [u8; 20],
    /// Our peer id.
    pub peer_id: [u8; 20],
    /// Tells the tracker we are the same client when our address changes.
    pub key: u32,
    /// The port announced: the listening port while incoming connections are accepted, otherwise
    /// a placeholder (trackers reject port 0; see
    /// [`SwarmConfig::announce_port`](crate::SwarmConfig::announce_port)).
    pub port: u16,
    /// Bytes uploaded in this session.
    pub uploaded: u64,
    /// Bytes downloaded in this session.
    pub downloaded: u64,
    /// Bytes still missing.
    pub left: u64,
    /// Why this is announced.
    pub event: TrackerEvent,
}

impl AnnounceRequest {
    /// For finding peers of a torrent whose size is not known yet: a large `left`, so trackers
    /// return seeders.
    pub(crate) fn lookup(info_hash: [u8; 20]) -> Self {
        Self {
            info_hash,
            peer_id: crate::identity::generate_peer_id(),
            key: 0,
            port: 6881,
            uploaded: 0,
            downloaded: 0,
            left: u64::MAX / 2,
            event: TrackerEvent::Started,
        }
    }
}

/// A tracker's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announced {
    /// The peers it named.
    pub peers: Vec<SocketAddr>,
    /// When to announce again.
    pub interval: Duration,
}

/// What is needed to (re)start a torrent's announces.
#[derive(Clone)]
pub(crate) struct Announcer {
    pub(crate) shared: Weak<Shared>,
    pub(crate) urls: Vec<Url>,
    pub(crate) private: bool,
    pub(crate) http: reqwest::Client,
    pub(crate) cfg: Arc<SwarmConfig>,
    /// Holds every announce task of the engine, so shutting down can wait for goodbyes.
    pub(crate) tasks: TaskTracker,
}

/// Running announces. Dropping them ends them without a goodbye.
pub(crate) struct Announces {
    peers: mpsc::Receiver<SocketAddr>,
    tasks: JoinSet<()>,
    leave: CancellationToken,
}

impl Announces {
    /// The next peer a tracker names.
    pub(crate) async fn next(&mut self) -> SocketAddr {
        match self.peers.recv().await {
            Some(peer) => peer,
            None => std::future::pending().await,
        }
    }

    /// Ends the announces, telling the trackers the torrent stopped.
    pub(crate) fn leave(mut self) {
        self.leave.cancel();
        self.tasks.detach_all();
    }
}

impl Announcer {
    /// Starts announcing to each tracker `policy` allows: none while it blocks traffic or
    /// trackers.
    pub(crate) fn start(&self, policy: Option<Policy>) -> Announces {
        let allowed = policy.is_none_or(|p| p.traffic_allowed && p.trackers_allowed);
        let udp_allowed = policy.is_none_or(|p| p.udp_allowed || p.bound_udp_allowed);
        let (tx, peers) = mpsc::channel(256);
        let leave = CancellationToken::new();
        let mut tasks = JoinSet::new();
        let urls: Vec<Url> = self
            .urls
            .iter()
            .filter(|url| allowed && (udp_allowed || url.scheme() != "udp"))
            .cloned()
            .collect();
        let together = if self.private { urls.len().max(1) } else { 1 };
        for urls in urls.chunks(together) {
            tasks.spawn(self.tasks.track_future(self.clone().run(
                urls.to_vec(),
                leave.clone(),
                tx.clone(),
            )));
        }
        Announces {
            peers,
            tasks,
            leave,
        }
    }

    /// Announces to the first of `urls` that answers, moving on when it stops answering.
    async fn run(self, urls: Vec<Url>, leave: CancellationToken, tx: mpsc::Sender<SocketAddr>) {
        let mut at = 0;
        // What the tracker at `at` was told last.
        let mut told: Option<AnnounceRequest> = None;
        let mut retry = RETRY_FIRST;
        while let Some(shared) = self.shared.upgrade() {
            let mut request = shared.announce_request();
            drop(shared);
            let complete = request.left == 0;
            request.event = match told {
                None => TrackerEvent::Started,
                Some(told) if complete && told.left > 0 => TrackerEvent::Completed,
                Some(_) => TrackerEvent::None,
            };
            let answer = tokio::select! {
                () = leave.cancelled() => break,
                answer = announce(&self.cfg, &self.http, &urls[at], &request) => answer,
            };
            let wait = match answer {
                Ok(answer) => {
                    told = Some(request);
                    retry = RETRY_FIRST;
                    self.note(None);
                    for peer in answer.peers {
                        // Closed: leaving, which the wait below notices.
                        let _ = tx.send(peer).await;
                    }
                    answer.interval
                }
                Err(error) => {
                    tracing::debug!(%error, tracker = urls[at].host_str(), "announce failed");
                    self.note(Some(error));
                    if urls.len() > 1 {
                        told = None;
                        at = (at + 1) % urls.len();
                        if at > 0 {
                            continue;
                        }
                    }
                    let wait = retry;
                    retry = (retry * 2).min(RETRY_LAST);
                    wait
                }
            };
            tokio::select! {
                () = leave.cancelled() => break,
                () = tokio::time::sleep(wait) => {}
                () = self.completed(), if !complete => {}
            }
        }
        if let Some(told) = told {
            let request = AnnounceRequest {
                event: TrackerEvent::Stopped,
                ..self.shared.upgrade().map_or(told, |s| s.announce_request())
            };
            let goodbye = announce(&self.cfg, &self.http, &urls[at], &request);
            let _ = tokio::time::timeout(GOODBYE_TIMEOUT, goodbye).await;
        }
    }

    /// Keeps why a private torrent's tracker turned us away, for [`crate::Torrent::tracker_error`].
    fn note(&self, error: Option<String>) {
        if let Some(shared) = self.shared.upgrade().filter(|s| s.meta.private) {
            *shared
                .tracker_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = error;
        }
    }

    /// Waits until every piece is stored.
    async fn completed(&self) {
        let Some(piece_done) = self.shared.upgrade().map(|s| Arc::clone(&s.piece_done)) else {
            return;
        };
        loop {
            let mut done = std::pin::pin!(piece_done.notified());
            // Before looking, so a piece finished in between is not missed.
            done.as_mut().enable();
            if self.shared.upgrade().is_none_or(|s| s.missing_bytes() == 0) {
                return;
            }
            done.await;
        }
    }
}

/// Announces to the UDP or HTTP tracker at `url` over the engine's network.
pub(crate) async fn announce(
    cfg: &SwarmConfig,
    http: &reqwest::Client,
    url: &Url,
    request: &AnnounceRequest,
) -> Result<Announced, String> {
    let allow_local = cfg.allow_local_trackers;
    if url.scheme() == "udp" {
        udp_tracker::announce(cfg.network.as_ref(), url, request, allow_local).await
    } else {
        http_tracker::announce(http, url, request, allow_local).await
    }
}
