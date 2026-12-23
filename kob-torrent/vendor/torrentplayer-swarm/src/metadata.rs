// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fetches the metadata of a magnet link from its swarm (BEP 9), over the engine's own network
//! path. Many peers are asked at once: most addresses in a public swarm do not answer, and the
//! first complete answer that matches the info hash wins.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use bytes::{Buf as _, BytesMut};
use sha1::Digest as _;
use tokio::io::AsyncReadExt as _;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use torrentplayer_net::Network;

use crate::announce::AnnounceRequest;
use crate::bencode::{self, Value};
use crate::dial::{Connected, Dialer};
use crate::magnet::Magnet;
use crate::metainfo::{Metainfo, MetainfoError};
use crate::peer::PeerError;
use crate::stream::PeerStream;
use crate::torrent::{Swarm, allowed_trackers};
use crate::udp_tracker::Counts;
use crate::wire::{self, MAX_FRAME, Message};

/// Metadata travels in pieces of this size.
const METADATA_PIECE: usize = 16 * 1024;
/// Largest metadata accepted: piece hashes for about 400,000 pieces.
const MAX_METADATA: usize = 8 * 1024 * 1024;
/// Peers asked at once, and at most per fetch.
const MAX_AT_ONCE: usize = 48;
const MAX_PEERS: usize = 1000;
/// Longest one peer may take after connecting.
const PEER_TIMEOUT: Duration = Duration::from_secs(20);
/// Requests in flight to one peer.
const REQUESTS: usize = 16;
/// The extended message id we ask peers to send metadata with.
const UT_METADATA_ID: u8 = 2;
const EXTENDED_HANDSHAKE: &[u8] = b"d1:md11:ut_metadatai2ee1:v17:kob-torrent 0.1.0e";

/// Why a magnet link's metadata could not be fetched.
#[derive(Debug, thiserror::Error)]
pub enum MetadataError {
    /// Every source of peers is exhausted and none of them had it.
    #[error("no peer had the torrent's metadata")]
    NoPeers,
    /// It took too long.
    #[error("timed out fetching the torrent's metadata")]
    Timeout,
    /// The metadata is authentic but unusable.
    #[error(transparent)]
    Metainfo(#[from] MetainfoError),
}

/// A magnet link's torrent.
#[derive(Debug, Clone)]
pub struct Resolved {
    /// The `.torrent` file, to keep for a later [`Metainfo::from_bytes`].
    pub torrent: Vec<u8>,
    /// What it says.
    pub meta: Metainfo,
    /// Peers found meanwhile, for [`Swarm::add`], with the one that answered first.
    pub peers: Vec<SocketAddr>,
}

impl Swarm {
    /// Fetches the metadata of `magnet` from peers its link, its trackers and the DHT name
    /// (the last two as configured), within `deadline`.
    ///
    /// # Errors
    ///
    /// Returns an error if no peer has it in time, or the torrent is refused (private).
    pub async fn fetch_metadata(
        &self,
        magnet: &Magnet,
        deadline: Duration,
    ) -> Result<Resolved, MetadataError> {
        let (info, peers) = tokio::time::timeout(deadline, self.ask_swarm(magnet))
            .await
            .map_err(|_| MetadataError::Timeout)?
            .ok_or(MetadataError::NoPeers)?;
        let torrent = torrent_file(&info, magnet);
        let meta = Metainfo::from_bytes(&torrent)?;
        Ok(Resolved {
            torrent,
            meta,
            peers,
        })
    }

    /// How many peers the UDP ones of `trackers` know for each torrent, whichever says most.
    /// Torrents none of them answers for within `deadline` are left out.
    pub async fn scrape(
        &self,
        trackers: &[url::Url],
        hashes: &[[u8; 20]],
        deadline: Duration,
    ) -> HashMap<[u8; 20], Counts> {
        crate::udp_tracker::scrape_all(
            self.cfg.network.as_ref(),
            trackers,
            hashes,
            self.cfg.allow_local_trackers,
            deadline,
        )
        .await
    }

    async fn ask_swarm(&self, magnet: &Magnet) -> Option<(Vec<u8>, Vec<SocketAddr>)> {
        let (tx, mut rx) = mpsc::channel(256);
        // Both sets abort their tasks when dropped.
        let _sources = self.find_peers(magnet, &tx);
        drop(tx);
        let mut searching = true;
        let mut asked: JoinSet<(SocketAddr, Result<Vec<u8>, PeerError>)> = JoinSet::new();
        let mut waiting: VecDeque<SocketAddr> = magnet.peers.iter().copied().collect();
        let mut known: HashSet<SocketAddr> = waiting.iter().copied().collect();
        loop {
            while asked.len() < MAX_AT_ONCE
                && let Some(addr) = waiting.pop_front()
            {
                let dialer = Arc::clone(&self.dialer);
                let (info_hash, peer_id) = (magnet.info_hash, self.peer_id);
                asked.spawn(async move { (addr, ask(&dialer, addr, info_hash, peer_id).await) });
            }
            tokio::select! {
                peer = rx.recv(), if searching => match peer {
                    Some(peer) => {
                        if known.len() < MAX_PEERS && known.insert(peer) {
                            waiting.push_back(peer);
                        }
                    }
                    None => searching = false,
                },
                Some(done) = asked.join_next() => match done {
                    Ok((addr, Ok(info))) => {
                        known.remove(&addr);
                        let peers = std::iter::once(addr).chain(known).collect();
                        return Some((info, peers));
                    }
                    Ok((addr, Err(error))) => {
                        tracing::trace!(%addr, %error, "no metadata from peer");
                    }
                    Err(error) => tracing::debug!(%error, "metadata task failed"),
                },
                else => return None,
            }
        }
    }

    /// Asks the trackers and the DHT for peers, all at once.
    fn find_peers(&self, magnet: &Magnet, tx: &mpsc::Sender<SocketAddr>) -> JoinSet<()> {
        let mut sources = JoinSet::new();
        if self.cfg.enable_trackers {
            let request = AnnounceRequest {
                peer_id: self.peer_id,
                key: self.key,
                ..AnnounceRequest::lookup(magnet.info_hash)
            };
            for url in allowed_trackers(&magnet.trackers, self.cfg.allow_local_trackers) {
                let (cfg, http, tx) = (Arc::clone(&self.cfg), self.http.clone(), tx.clone());
                sources.spawn(async move {
                    match crate::announce::announce(&cfg, &http, &url, &request).await {
                        Ok(answer) => {
                            for peer in answer.peers {
                                let _ = tx.send(peer).await;
                            }
                        }
                        Err(error) => tracing::debug!(%error, "metadata announce failed"),
                    }
                });
            }
        }
        if let Some(node) = &self.dht {
            let (node, info_hash, tx) = (Arc::clone(node), magnet.info_hash, tx.clone());
            let policy = self.cfg.network.as_ref().map(Network::subscribe);
            sources.spawn(async move { node.find_peers(policy.as_ref(), info_hash, &tx).await });
        }
        sources
    }
}

/// A `.torrent` file around a raw info dictionary.
fn torrent_file(info: &[u8], magnet: &Magnet) -> Vec<u8> {
    let mut out = b"d".to_vec();
    if !magnet.trackers.is_empty() {
        out.extend_from_slice(b"13:announce-listl");
        for tracker in &magnet.trackers {
            let tracker = tracker.as_str();
            out.extend_from_slice(format!("l{}:{tracker}e", tracker.len()).as_bytes());
        }
        out.push(b'e');
    }
    out.extend_from_slice(b"4:info");
    out.extend_from_slice(info);
    out.push(b'e');
    out
}

/// Fetches the info dictionary from one peer; what it returns matches `info_hash`.
async fn ask(
    dialer: &Dialer,
    addr: SocketAddr,
    info_hash: [u8; 20],
    peer_id: [u8; 20],
) -> Result<Vec<u8>, PeerError> {
    let Connected {
        stream,
        mut lease,
        extensions,
        ..
    } = dialer
        .connect(
            addr,
            dialer.cfg.connect_timeout,
            &info_hash,
            &peer_id,
            false,
            |_| {},
        )
        .await?;
    if !extensions {
        return Err(PeerError::Invalid("peer without extensions"));
    }
    let info = tokio::select! {
        info = tokio::time::timeout(PEER_TIMEOUT, download(stream)) => {
            info.map_err(|_| PeerError::Timeout)??
        }
        // The network mode changed or the kill switch engaged.
        () = async {
            match lease.as_mut() {
                Some(lease) => lease.revoked().await,
                None => std::future::pending().await,
            }
        } => return Err(PeerError::Timeout),
    };
    if sha1::Sha1::digest(&info).as_slice() != info_hash {
        return Err(PeerError::Invalid("metadata"));
    }
    Ok(info)
}

/// Metadata being put together.
struct Transfer {
    /// The id the peer wants our requests sent with.
    id: u8,
    pieces: Vec<Option<Vec<u8>>>,
    size: usize,
    next: usize,
}

impl Transfer {
    /// From the peer's extended handshake.
    fn start(payload: &[u8]) -> Option<Self> {
        let hello = bencode::decode(payload).ok()?;
        let int = |value: Option<&Value<'_>>| match value {
            Some(Value::Int(i)) => usize::try_from(*i).ok(),
            _ => None,
        };
        let id = int(hello.get(b"m")?.get(b"ut_metadata"))?;
        let size = int(hello.get(b"metadata_size"))?;
        if size == 0 || size > MAX_METADATA {
            return None;
        }
        Some(Self {
            id: u8::try_from(id).ok().filter(|id| *id != 0)?,
            pieces: vec![None; size.div_ceil(METADATA_PIECE)],
            size,
            next: 0,
        })
    }

    /// Appends a request for the next piece, if any is left to ask for.
    fn request(&mut self, out: &mut Vec<u8>) {
        if self.next < self.pieces.len() {
            let body = format!("d8:msg_typei0e5:piecei{}ee", self.next);
            extended(self.id, body.as_bytes(), out);
            self.next += 1;
        }
    }

    /// Takes a metadata message; `false` if the peer refused or broke the protocol.
    fn receive(&mut self, payload: &[u8]) -> bool {
        let Ok((message, used)) = bencode::decode_prefix(payload) else {
            return false;
        };
        let (Some(Value::Int(1)), Some(Value::Int(piece))) =
            (message.get(b"msg_type"), message.get(b"piece"))
        else {
            // A request (0) is not answered; a refusal (2) ends it.
            return message.get(b"msg_type") == Some(&Value::Int(0));
        };
        let Ok(piece) = usize::try_from(*piece) else {
            return false;
        };
        let data = &payload[used..];
        let expected = self
            .size
            .saturating_sub(piece.saturating_mul(METADATA_PIECE))
            .min(METADATA_PIECE);
        let Some(slot) = self
            .pieces
            .get_mut(piece)
            .filter(|_| data.len() == expected)
        else {
            return false;
        };
        *slot = Some(data.to_vec());
        true
    }

    fn finished(&self) -> Option<Vec<u8>> {
        let pieces: Option<Vec<&[u8]>> = self.pieces.iter().map(Option::as_deref).collect();
        pieces.map(|p| p.concat())
    }
}

fn extended(id: u8, payload: &[u8], out: &mut Vec<u8>) {
    let len = u32::try_from(payload.len() + 2).unwrap_or(0);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&[20, id]);
    out.extend_from_slice(payload);
}

async fn download(mut stream: PeerStream) -> Result<Vec<u8>, PeerError> {
    let mut out = Vec::new();
    extended(0, EXTENDED_HANDSHAKE, &mut out);
    stream.write.send(&mut out).await?;
    let mut buf = BytesMut::with_capacity(32 * 1024);
    let mut transfer: Option<Transfer> = None;
    loop {
        out.clear();
        while let Some((frame, used)) = wire::split_frame(&buf, MAX_FRAME)? {
            match (wire::parse(frame)?, &mut transfer) {
                (Message::Extended { id: 0, payload }, None) => {
                    let mut started =
                        Transfer::start(payload).ok_or(PeerError::Invalid("metadata offer"))?;
                    for _ in 0..REQUESTS {
                        started.request(&mut out);
                    }
                    transfer = Some(started);
                }
                (
                    Message::Extended {
                        id: UT_METADATA_ID,
                        payload,
                    },
                    Some(transfer),
                ) => {
                    if !transfer.receive(payload) {
                        return Err(PeerError::Invalid("metadata message"));
                    }
                    if let Some(info) = transfer.finished() {
                        return Ok(info);
                    }
                    transfer.request(&mut out);
                }
                _ => {}
            }
            buf.advance(used);
        }
        stream.write.send(&mut out).await?;
        if stream.read.read_buf(&mut buf).await? == 0 {
            return Err(PeerError::Invalid("connection: closed early"));
        }
    }
}
