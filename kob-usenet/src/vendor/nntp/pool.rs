use std::collections::{HashMap, VecDeque};
use std::future::{Future, poll_fn};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::Poll;
use std::time::{Duration, Instant};

use crate::vendor::core::trace::{Outcome, Probe, Reason, Step};
use tokio::sync::{Notify, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::vendor::nntp::article::{Body, Expect};
use crate::vendor::nntp::breaker::{Attempt, Outcome as BreakerOutcome};
use crate::vendor::nntp::client::{BodySink, Lane};
use crate::vendor::nntp::connection::{ConnectionStats, Link, Phase, Timing, validate_message_id};
use crate::vendor::nntp::downloads::{Downloads, Permit};
use crate::vendor::nntp::keep_warm::{KEEP_WARM_CONNECTIONS, KEEP_WARM_EVERY, KeepWarm};
use crate::vendor::nntp::missing::{Missing, UNSTREAMABLE};
use crate::vendor::nntp::pace::{CacheTurns, Flight, Pace};
use crate::vendor::nntp::stages::{
    Assigned, ConnectTimes, LoadAtAssign, ReplyTimes, RequestTrace, StageClock,
};
use crate::vendor::nntp::stats::{PauseKind, Paused, Stats, Workload, outcome};
use crate::vendor::nntp::{Connection, Endpoint, Error, Progress, Usage};

/// Retries after this request's own read failed at the connection level (stale idle
/// socket, stall) before giving up.
const MAX_RETRIES: usize = 2;
/// Re-dispatches of requests lost unanswered when their connection died under another
/// request; bounds a provider that drops every connection.
const MAX_UNANSWERED: usize = 16;
/// After a connect fails with no other connection live or connecting, requests fail
/// fast for this long instead of each waiting out its own connect.
const CONNECT_BACKOFF: Duration = Duration::from_secs(1);
/// A connect that never reached the provider while others are open holds back new
/// connects for [`CONNECT_BACKOFF`], doubling up to this while they keep failing.
const MAX_CONNECT_BACKOFF: Duration = Duration::from_secs(30);
/// A refused connect shrinks the limit to the connections we have; it then regrows by
/// one per step.
const THROTTLE_STEP: Duration = Duration::from_secs(5);
/// First pause after the provider refuses a login; it doubles up to
/// [`MAX_LOGIN_PAUSE`] while logins keep failing.
const LOGIN_PAUSE: Duration = Duration::from_secs(60);
const MAX_LOGIN_PAUSE: Duration = Duration::from_secs(600);
/// First pause after the provider has no free connection while none of ours is open.
const LIMIT_PAUSE: Duration = Duration::from_secs(5);
const MAX_LIMIT_PAUSE: Duration = Duration::from_secs(60);
/// Playback gives up waiting for a download slot and connection after this long.
const STREAM_WAIT: Duration = Duration::from_secs(30);
/// Playback waits at most this long (or half the endpoint timeout) for a new connection
/// while another is live, then pipelines on that one.
const STREAM_CONNECT_WAIT: Duration = Duration::from_secs(3);
/// Playback waits at most this long (or half the endpoint timeout) for another task's
/// in-flight connect when live connections exist, then pipelines on live sockets.
const PEER_CONNECT_PATIENCE: Duration = Duration::from_millis(200);
/// Silence duration in `Reply`, `Transfer` or `Draining` before a connection is
/// deprioritized in worker selection.
const STALL_SUSPECT_AGE: Duration = Duration::from_millis(500);
/// How long a hedge avoiding a known stalled connection waits (without holding a
/// download permit) for an idle or spare socket before falling back to the least-loaded
/// healthy socket.
const FRESH_FALLBACK_WAIT: Duration = Duration::from_millis(80);
/// How long a direct hedge without a specific avoided connection waits for an idle or
/// spare socket before falling back to pipelining.
const FRESH_IDLE_WAIT: Duration = Duration::from_millis(250);
/// From this effective limit up, background work leaves one connection slot for playback.
const STREAM_HEADROOM_MIN_CONNECTIONS: usize = 4;
/// From this effective limit up, work below cache leaves another slot for a cache reader,
/// whose first read would otherwise wait for a full pipeline to drain.
const CACHE_HEADROOM_MIN_CONNECTIONS: usize = 16;
/// Background work stays bounded this long after the last playback request: reads and
/// seeks come in bursts.
pub(crate) const STREAM_LINGER: Duration = Duration::from_secs(2);
/// While bounded, background work leaves playback the connections it holds plus this
/// many, a seek's first reads, up to a quarter of the limit.
const STREAM_SPARE: usize = 4;
/// While a cache reader is active or lingering, work below it leaves it the connections
/// it holds plus this many, up to three quarters of the limit: lane isolation keeps cache
/// reads from pipelining behind downloads, so without idle connections they wait for
/// whole pipelines to drain.
const CACHE_SPARE: usize = 4;
/// Connections kept idle for seeks beside a cache-ahead, up to a quarter of the limit: a 2 MB
/// seek is three or four 722 KB articles, and the previous seek's abandoned bodies can still
/// be draining on as many again.
const SEEK_CONNECTIONS: usize = 8;
/// Cache requests in flight across the pool, at least one per connection: what is pipelined
/// on a shared link is what a seek has to wait for.
const CACHE_FLIGHT: usize = 16;
/// A connection that moved body data this recently still has its congestion window open.
/// The provider restarts slow start on one left idle: about six round trips for an article.
const WARM_WITHIN: Duration = Duration::from_secs(1);
/// Bodies work below viewers keeps on a connection of a large pool: the one in progress
/// and the next, enough to keep it moving without a round trip between them, and all that
/// is left to drain when a viewer comes back.
const YIELD_DEPTH: usize = 2;
/// How often a waiting quick check looks again, for changes no connection announces.
const LIGHT_RECHECK: Duration = Duration::from_millis(50);

const fn cache_depth(limit: usize, depth: usize) -> usize {
    let wanted = CACHE_FLIGHT.div_ceil(if limit == 0 { 1 } else { limit });
    if wanted < depth { wanted } else { depth }
}

/// Connections kept for seeks beside a cache-ahead on a pool of `limit`.
const fn seek_connections(limit: usize) -> usize {
    if limit < STREAM_HEADROOM_MIN_CONNECTIONS {
        return 0;
    }
    let quarter = limit / 4;
    if quarter < SEEK_CONNECTIONS {
        quarter
    } else {
        SEEK_CONNECTIONS
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PoolConfig {
    /// Provider connection limit; never exceeded.
    pub max_connections: usize,
    /// BODY requests in flight per connection.
    pub pipeline_depth: usize,
    /// Connections with nothing to do for this long are closed with QUIT, down to
    /// `min_connections`; those stay open and silent until the provider drops them.
    pub idle_timeout: Duration,
    /// Warm floor: idle connections are not closed below this many while the quota
    /// lasts. [`Client::warm`](crate::vendor::nntp::Client::warm) reopens the ones that die.
    pub min_connections: usize,
}

/// Connections to one provider. Each connection is owned by its own task, which
/// pipelines requests and reads every reply to completion, so a caller that stops
/// waiting never desynchronises the connection. Clones are handles to the same pool.
#[derive(Clone)]
pub struct Pool {
    endpoint: Endpoint,
    config: PoolConfig,
    downloads: Arc<Downloads>,
    /// Requests holding a ticket.
    busy: Arc<AtomicUsize>,
    warm_busy: Arc<AtomicUsize>,
    /// Playback requests waiting for global admission or a provider connection.
    stream_waiting: Arc<AtomicUsize>,
    /// Playback requests holding a download slot and waiting for a connection.
    stream_parked: Arc<AtomicUsize>,
    /// [`Workload::Cache`] requests holding a download slot and waiting for a
    /// connection; lower-ranked background work takes none meanwhile.
    cache_parked: Arc<AtomicUsize>,
    /// Taken in request order by each reader's [`Workload::Cache`] requests choosing a
    /// connection, so its next segment is not outrun by the read-ahead parked behind it.
    cache_turns: Arc<CacheTurns>,
    /// Jobs with a request parked while below their even share of connections, under
    /// [`YIELD_DEPTH`]: jobs above theirs let connections drain, or their backlog refills
    /// every slot before it is ever idle.
    lanes_waiting: LanesWaiting,
    pace: Arc<Pace>,
    keep: Arc<KeepWarm>,
    state: Arc<Mutex<State>>,
    changed: Arc<Notify>,
    /// Cancelled by [`retire`](Self::retire): connects still on their way to the
    /// provider stop, so a retired route opens no socket after the cutover.
    retired: CancellationToken,
    /// Counts every failed connect, background ones included.
    stats: Arc<Stats>,
    stream_wait: Duration,
    /// `weight-large` experiment: articles of [`LARGE_ARTICLE`] or more weigh a full depth.
    weight_large: bool,
    /// How long the provider keeps articles; `None` for as long as anyone.
    retention: Option<Duration>,
    /// One permit per open connection, shared by every pool on the same account, so a
    /// pool replacing another opens connections only as the old one closes them.
    account: Arc<Semaphore>,
    /// Shared by the handles to this pool; the last one dropped closes it.
    owners: Arc<()>,
}

/// Articles this large are never pipelined under `weight-large`.
const LARGE_ARTICLE: u32 = 2_097_152;

#[derive(Default)]
struct State {
    workers: Vec<Worker>,
    /// Reserved from before the handshake until the socket closes, including QUIT.
    slots: usize,
    connecting: usize,
    closing: bool,
    /// `(limit, since)` after the provider turned a connect away while others were up.
    throttle: Option<(usize, Instant)>,
    /// Set when a connect could not reach the provider while others were up.
    backoff: Option<Backoff>,
    /// Last connect failure on a pool with nothing else live.
    failed_at: Option<Instant>,
    /// Why that connect failed; cleared once one succeeds.
    connect_error: Option<Arc<str>>,
    /// That connect failed at the SOCKS5 proxy, not at the provider.
    route_failed: bool,
    connected: bool,
    /// New connects wait: the provider refused the login, or had no free connection,
    /// while none of ours was open. Cleared when a connect succeeds.
    pause: Option<Pause>,
    /// Numbers probes, so only the probe that holds a pause's flag can release it.
    probes: u64,
    /// [`Pool::retry`] logins in flight; another retry waits for them.
    retrying: usize,
    /// Playback requests in [`Pool::fetch`]; background work is bounded meanwhile.
    streams: Presence,
    /// [`Workload::Cache`] requests in [`Pool::fetch`]; work below them is bounded meanwhile.
    caches: Presence,
    /// Rotating tie-breaker for equal-load worker selection.
    next_pick: usize,
    /// Fresh hedges waiting for an idle socket, each with the connection it avoids.
    fresh_waiters: Vec<Option<u32>>,
}

struct Pause {
    kind: PauseKind,
    set_at: Instant,
    until: Instant,
    delay: Duration,
    reason: Arc<str>,
    /// The one connect allowed after the pause ended, while it runs.
    probing: Option<u64>,
}

impl PauseKind {
    const fn ladder(self) -> (Duration, Duration) {
        match self {
            Self::Login => (LOGIN_PAUSE, MAX_LOGIN_PAUSE),
            Self::Limit => (LIMIT_PAUSE, MAX_LIMIT_PAUSE),
        }
    }
}

#[derive(Clone, Copy)]
struct Backoff {
    until: Instant,
    delay: Duration,
    failures: u32,
    /// Whether any failure in this retry sequence reached the provider (post-accept).
    reached: bool,
}

impl State {
    fn reserve(&mut self, slots: usize) {
        self.slots += slots;
        self.connecting += slots;
    }

    const fn presence(&mut self, cache: bool) -> &mut Presence {
        if cache {
            &mut self.caches
        } else {
            &mut self.streams
        }
    }

    /// Until when new connects wait; never while nothing is open, so an outage still
    /// gets noticed.
    fn held(&self, open: usize) -> Option<Instant> {
        self.backoff
            .map(|backoff| backoff.until)
            .filter(|&until| open > 0 && Instant::now() < until)
    }

    /// Whether a connect may start now: nothing paused, or a pause that ended with its
    /// probe not yet sent.
    fn may_dial(&self, now: Instant) -> bool {
        self.pause.is_none() || self.probe_due(now)
    }

    /// A pause ended and its probe is not yet sent.
    fn probe_due(&self, now: Instant) -> bool {
        self.pause
            .as_ref()
            .is_some_and(|pause| now >= pause.until && pause.probing.is_none())
    }

    /// Takes up to `want` connects, and the probe id when the first is the probe: after
    /// a pause ends, one connect goes alone and decides.
    fn take_dials(&mut self, want: usize, now: Instant) -> (usize, Option<u64>) {
        match &mut self.pause {
            _ if want == 0 => (0, None),
            None => (want, None),
            Some(pause) if now >= pause.until && pause.probing.is_none() => {
                self.probes += 1;
                pause.probing = Some(self.probes);
                (1, Some(self.probes))
            }
            Some(_) => (0, None),
        }
    }

    /// Pauses new connects after a refusal by a connect that `started`. Returns whether
    /// this starts a run of refusals, and the pause left.
    fn pause(
        &mut self,
        kind: PauseKind,
        reason: &str,
        started: Instant,
        now: Instant,
    ) -> (bool, Duration) {
        let (first, max) = kind.ladder();
        let (new_run, delay) = match &self.pause {
            // Started before the pause, so refused in the same burst: no extra step.
            Some(pause) if pause.kind == kind && started < pause.set_at => {
                return (false, pause.until.saturating_duration_since(now));
            }
            Some(pause) if pause.kind == kind => (false, (pause.delay * 2).min(max)),
            _ => (true, first),
        };
        self.pause = Some(Pause {
            kind,
            set_at: now,
            until: now + delay,
            delay,
            reason: reason.into(),
            probing: None,
        });
        (new_run, delay)
    }

    /// Probe `id` ended; if it failed, the pause was already set again. A newer probe
    /// keeps its flag.
    fn end_probe(&mut self, id: u64) {
        if let Some(pause) = &mut self.pause
            && pause.probing == Some(id)
        {
            pause.probing = None;
        }
    }

    fn live(&self) -> usize {
        self.workers.iter().filter(|w| !w.tx.is_closed()).count()
    }

    /// Effective connection limit, regrowing one per [`THROTTLE_STEP`] after a throttle.
    fn limit(&self, max: usize) -> usize {
        self.throttle.map_or(max, |(limit, since)| {
            let steps = since.elapsed().as_secs() / THROTTLE_STEP.as_secs();
            limit
                .saturating_add(usize::try_from(steps).unwrap_or(usize::MAX))
                .min(max)
        })
    }

    /// When a throttled limit next rises; nothing announces it, so waiters set a timer.
    fn next_growth(&self, max: usize) -> Option<Instant> {
        let (_, since) = self.throttle?;
        (self.limit(max) < max).then(|| {
            let steps = since.elapsed().as_secs() / THROTTLE_STEP.as_secs();
            since + THROTTLE_STEP * u32::try_from(steps + 1).unwrap_or(u32::MAX)
        })
    }

    /// Holds back new connects after one that `started` failed to reach the provider;
    /// `true` when this starts a new run of failures. `reached` records whether the
    /// failure happened after the provider accepted the socket.
    fn back_off(&mut self, started: Instant, now: Instant, reached: bool) -> bool {
        match &mut self.backoff {
            // Judged by start time: a slow failure is still a retry, not a new run.
            Some(backoff) if started < backoff.until + backoff.delay => {
                backoff.failures += 1;
                backoff.reached |= reached;
                // A burst started before the hold fails within it; only a retry after it lengthens it.
                if started >= backoff.until {
                    backoff.delay = (backoff.delay * 2).min(MAX_CONNECT_BACKOFF);
                    backoff.until = now + backoff.delay;
                }
                false
            }
            _ => {
                self.backoff = Some(Backoff {
                    until: now + CONNECT_BACKOFF,
                    delay: CONNECT_BACKOFF,
                    failures: 1,
                    reached,
                });
                true
            }
        }
    }
}

/// Why [`Pool::fetch`] failed.
pub(crate) enum Failure {
    /// No connection could be opened and none was live: the provider is unreachable.
    Connect(Error),
    /// No connection could be opened and none was live because the SOCKS5 proxy failed.
    /// Says nothing about the provider.
    Route(Error),
    /// New connects wait after a refused login or a full connection limit, and none is
    /// open. Requests move on to the next provider; the circuit breaker is not told.
    Paused(Error),
    Request(Error),
}

struct Worker {
    lane: AtomicU64,
    /// The lane belongs to a [`Workload::Cache`] reader.
    cached: AtomicBool,
    tx: mpsc::Sender<Request>,
    load: Arc<AtomicUsize>,
    /// Requests on it whose caller is still waiting.
    wanted: Arc<AtomicUsize>,
    task: tokio::task::AbortHandle,
    link: Arc<Link>,
}

/// A connection's sender, load, requests ahead, id, and how it was come by.
type Picked = (mpsc::Sender<Request>, Load, usize, u32, Taken);

/// A new connection's sender, load, id, handshake times and wanted count.
type Opened = (
    mpsc::Sender<Request>,
    Load,
    u32,
    ConnectTimes,
    Arc<AtomicUsize>,
);

/// How a request came by its connection.
struct Taken {
    /// Handshake times, if it was opened for this request.
    opened: Option<ConnectTimes>,
    warm: bool,
    /// Held while the caller still wants the reply, so a seek can tell a body it may
    /// wait behind from one that was abandoned.
    wanted: Option<Load>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Body,
    Stat,
}

/// Who a request is for, so its completion lands in the right counters and trace.
#[derive(Clone)]
pub(crate) struct Tag {
    pub(crate) workload: Workload,
    pub(crate) provider: u16,
    pub(crate) stats: Option<Arc<Stats>>,
    /// Breaker attempt for this request, settled from the drain outcome if the caller leaves.
    pub(crate) attempt: Option<Attempt>,
    pub(crate) probe: Option<Probe>,
    pub(crate) progress: Option<Progress>,
    /// Where the article must be posted; see [`Connection::read_body_with`].
    pub(crate) expect: Option<Expect>,
    /// Geometry the body must have; see [`Connection::read_body_with`].
    pub(crate) expected: crate::vendor::nntp::BodyExpectation,
    /// Gets bodies whose caller left before they arrived.
    pub(crate) sink: Option<Arc<OnceLock<BodySink>>>,
    /// Remembers an article whose streamed copy came damaged; see `Client::streams`.
    pub(crate) unstreamable: Option<Arc<Missing>>,
    /// Waits for a connection with nothing in flight rather than pipeline behind
    /// another request: a hedge queued behind a slow article is as slow as it.
    pub(crate) fresh: bool,
    /// Connection id of the stalled attempt this hedge is racing, avoided when choosing
    /// a worker.
    pub(crate) avoid_connection: Option<u32>,
    /// A provider's miss is remembered, so later requests skip that provider.
    pub(crate) remember: bool,
    pub(crate) lane: Option<Lane>,
    /// Skips admission and the hold for viewers; see [`Pool::light_worker`].
    pub(crate) light: bool,
    /// Set on playback and cache-ahead bodies.
    pub(crate) stages: Option<StageClock>,
}

impl Tag {
    pub(crate) const UNTRACKED: Self = Self {
        workload: Workload::Stream,
        provider: 0,
        stats: None,
        attempt: None,
        probe: None,
        progress: None,
        expect: None,
        expected: crate::vendor::nntp::BodyExpectation::NONE,
        sink: None,
        unstreamable: None,
        fresh: false,
        avoid_connection: None,
        remember: true,
        lane: None,
        light: false,
        stages: None,
    };

    fn step(&self, step: Step) {
        if let Some(probe) = &self.probe {
            probe.step(step);
        }
    }
}

type Reply = Result<Option<Body>, Error>;

/// One attempt on one connection. Records its outcome exactly once: when answered,
/// before the caller sees the reply, or else when dropped. The ticket then releases
/// the permit and connection load.
struct Request {
    command: Command,
    message_id: String,
    /// `None` answers a STAT. Taken by [`answer`](Self::answer).
    reply: Option<oneshot::Sender<Reply>>,
    tag: Tag,
    started: Instant,
    recorded: bool,
    trace: Option<Box<RequestTrace>>,
    _ticket: Ticket,
}

impl Request {
    fn answer(mut self, result: Reply, decode: Duration, replied: bool, drain_cut: bool) {
        let reply = self.reply.take();
        let bytes = match &result {
            Ok(Some(body)) => u32::try_from(body.data.len()).unwrap_or(u32::MAX),
            _ => 0,
        };
        // A strict reader may have been served part of a damaged copy, so the copy counts
        // against the provider and its article stops streaming, even without its caller.
        let damaged = self.tag.progress.as_ref().is_some_and(|p| p.strict)
            && matches!(
                result,
                Err(Error::CrcMismatch { .. } | Error::Yenc(_) | Error::TooLarge)
            );
        if damaged && let Some(unstreamable) = &self.tag.unstreamable {
            unstreamable.insert(UNSTREAMABLE, &self.message_id);
        }
        let left = reply.as_ref().is_none_or(oneshot::Sender::is_closed);
        let local_cutoff = left && matches!(result, Err(Error::Timeout)) && drain_cut && !replied;
        let ended = match &result {
            Err(error) if damaged => outcome(error),
            // Local pre-reply cleanup cutoff on an abandoned request: close the socket
            // without counting it as a provider failure.
            _ if local_cutoff => Outcome::Cancelled,
            // The caller stopped waiting, and the drain lost the connection.
            Err(error) if left && !error.is_connection_reusable() => outcome(error),
            // The caller stopped waiting; the reply was drained anyway.
            _ if left => Outcome::Cancelled,
            Ok(_) => Outcome::Retrieved,
            Err(error) => outcome(error),
        };
        if matches!((&ended, &result), (Outcome::Retrieved, Ok(Some(_))))
            && let Some(trace) = self.trace.take()
        {
            trace.delivered(bytes);
        }
        self.record(ended, bytes, decode);
        let abandoned_outcome = match &result {
            Ok(Some(_)) => Some(BreakerOutcome::Success),
            Ok(None) | Err(Error::NotFound) => Some(BreakerOutcome::Miss),
            Err(error) if error.is_bad_copy() => Some(BreakerOutcome::Miss),
            Err(Error::Timeout) if drain_cut && !replied => None,
            Err(Error::Timeout) => Some(BreakerOutcome::Failure),
            _ => None,
        };
        let delivered = if let Some(reply) = reply.filter(|r| !r.is_closed()) {
            reply.send(result).is_ok()
        } else {
            if let (Ok(Some(body)), Some(sink)) =
                (&result, self.tag.sink.as_ref().and_then(|s| s.get()))
            {
                sink(&self.message_id, self.tag.workload, body, true);
            }
            false
        };
        // Settle the original breaker attempt (preserving probe identity) when the caller
        // left before receiving the reply. A local pre-reply cleanup cutoff is dropped
        // unrecorded so a healthy slow provider is not penalized by ordinary seeks.
        if !delivered
            && let Some(outcome) = abandoned_outcome
            && let Some(attempt) = &self.tag.attempt
            && attempt.finish(outcome)
            && let Some(stats) = &self.tag.stats
        {
            stats.tripped();
        }
    }

    fn record(&mut self, outcome: Outcome, bytes: u32, decode: Duration) {
        self.recorded = true;
        if let Some(trace) = self.trace.take() {
            trace.abandoned();
        }
        if let Some(stats) = &self.tag.stats {
            stats.record(self.tag.workload, outcome, bytes, self.started.elapsed());
        }
        self.tag.step(Step::Done {
            provider: self.tag.provider,
            outcome,
            bytes,
            decode_ns: u32::try_from(decode.as_nanos()).unwrap_or(u32::MAX),
        });
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        if self.recorded {
            return;
        }
        // Unanswered: the connection died, or the caller left before it was sent.
        if self.reply.as_ref().is_none_or(oneshot::Sender::is_closed) {
            self.record(Outcome::Cancelled, 0, Duration::ZERO);
        } else {
            // Re-dispatched, so not a provider failure; the error that ended the
            // connection is counted on the request it hit.
            self.tag.stats = None;
            self.record(Outcome::NotRetrieved(Reason::Network), 0, Duration::ZERO);
        }
    }
}

/// Held for exactly the life of one request; dropping it is the completion.
struct Ticket {
    // First, so a waiter woken by the connection's load sees these bytes gone.
    _flight: Flight,
    // Before `_download`, so the count drops before the slots go to the next waiter.
    _held: Option<Held>,
    _download: Permit,
    _load: Load,
    _busy: Load,
    _warm: Option<Load>,
}

/// A permit's slots counted in its requester's [`Probe::held`] for as long as it holds
/// them, so the count cannot drift from the permits.
struct Held(Arc<AtomicUsize>, usize);

impl Held {
    fn count(probe: Option<&Probe>, download: &Permit) -> Option<Self> {
        let held = probe?.held.as_ref()?;
        let slots = download.slots();
        held.fetch_add(slots, Ordering::Relaxed);
        Some(Self(Arc::clone(held), slots))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::Relaxed);
    }
}

pub(crate) struct Load(Arc<AtomicUsize>, Option<Arc<Notify>>);

impl Load {
    pub(crate) fn acquire(load: &Arc<AtomicUsize>) -> Self {
        load.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(load), None)
    }

    /// A connection's load; its release wakes requests waiting for an idle one.
    fn watched(load: &Arc<AtomicUsize>, changed: &Arc<Notify>) -> Self {
        load.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(load), Some(Arc::clone(changed)))
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
        if let Some(changed) = &self.1 {
            changed.notify_waiters();
        }
    }
}

impl Pool {
    /// `downloads` caps in-flight requests across every provider sharing it.
    pub fn new(
        endpoint: Endpoint,
        config: PoolConfig,
        downloads: Arc<Downloads>,
    ) -> Result<Self, Error> {
        if config.max_connections == 0 || config.pipeline_depth == 0 {
            return Err(Error::InvalidArgument("pool config"));
        }
        let retired = endpoint.route.retired.child_token();
        let changed: Arc<Notify> = Arc::default();
        let keep = Arc::new(KeepWarm::new(
            Arc::clone(downloads.viewers()),
            KEEP_WARM_CONNECTIONS.min(seek_connections(config.max_connections)),
            Arc::clone(&changed),
        ));
        Ok(Self {
            endpoint,
            config,
            downloads,
            keep,
            busy: Arc::default(),
            warm_busy: Arc::default(),
            stream_waiting: Arc::default(),
            stream_parked: Arc::default(),
            cache_parked: Arc::default(),
            cache_turns: Arc::default(),
            lanes_waiting: LanesWaiting::new(&changed),
            pace: Arc::new(Pace::waking(Arc::clone(&changed))),
            state: Arc::default(),
            changed,
            retired,
            stats: Arc::default(),
            stream_wait: STREAM_WAIT,
            weight_large: false,
            retention: None,
            account: Arc::new(Semaphore::new(config.max_connections)),
            owners: Arc::default(),
        })
    }

    /// Shares the account's connection limit with other pools on it: `account` holds one
    /// permit per connection the account allows.
    #[must_use]
    pub fn with_account(mut self, account: Arc<Semaphore>) -> Self {
        self.account = account;
        self
    }

    /// Whether `other` is a handle to this same pool.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    pub(crate) fn set_stats(&mut self, stats: Arc<Stats>) {
        self.keep.set_stats(Arc::clone(&stats));
        self.stats = stats;
    }

    /// Whether this pool is on the first priority level, the only one kept warm.
    pub(crate) fn set_keep_warm(&self, primary: bool) {
        self.keep.set_primary(primary);
    }

    pub(crate) fn note_viewer(&self, message_id: &str) {
        self.keep.note(message_id);
    }

    /// Open connections that moved a body or a keep-warm reply within [`WARM_WITHIN`].
    pub(crate) fn warm_connections(&self) -> usize {
        self.lock()
            .workers
            .iter()
            .filter(|w| !w.tx.is_closed())
            .filter(|w| w.link.since_traffic().is_some_and(|age| age <= WARM_WITHIN))
            .count()
    }

    #[cfg(test)]
    pub(crate) const fn with_stream_wait(mut self, wait: Duration) -> Self {
        self.stream_wait = wait;
        self
    }

    /// Articles older than `retention` are not asked of this provider.
    #[must_use]
    pub const fn with_retention(mut self, retention: Duration) -> Self {
        self.retention = Some(retention);
        self
    }

    /// Whether an article `age` old is past this provider's retention.
    pub(crate) fn outlives(&self, age: Option<Duration>) -> bool {
        self.retention
            .zip(age)
            .is_some_and(|(kept, age)| age > kept)
    }

    /// The `weight-large` experiment: articles of 2,097,152 bytes or more take a whole
    /// connection's permits whatever the depth.
    #[must_use]
    pub const fn with_weight_large(mut self, on: bool) -> Self {
        self.weight_large = on;
        self
    }

    /// Fetches and decodes one body (message-id without angle brackets).
    pub async fn body(&self, message_id: &str) -> Result<Body, Error> {
        validate_message_id(message_id)?;
        match self.fetch(Command::Body, message_id, &Tag::UNTRACKED).await {
            Ok(body) => body.ok_or(Error::Protocol),
            Err(
                Failure::Connect(error)
                | Failure::Route(error)
                | Failure::Paused(error)
                | Failure::Request(error),
            ) => Err(error),
        }
    }

    /// Whether the provider has the article: `Ok` if so, [`Error::NotFound`] if not.
    pub async fn stat(&self, message_id: &str) -> Result<(), Error> {
        validate_message_id(message_id)?;
        match self.fetch(Command::Stat, message_id, &Tag::UNTRACKED).await {
            Ok(_) => Ok(()),
            Err(
                Failure::Connect(error)
                | Failure::Route(error)
                | Failure::Paused(error)
                | Failure::Request(error),
            ) => Err(error),
        }
    }

    /// Opens connections concurrently until `connections` (capped at the limit) are open
    /// or connecting. Best effort: failures are left to the next request.
    pub async fn prewarm(&self, connections: usize) {
        let reserved = {
            let mut state = self.lock();
            if state.closing {
                return;
            }
            state.workers.retain(|w| !w.tx.is_closed());
            let open = state.slots;
            let backoff = open == 0
                && state
                    .failed_at
                    .is_some_and(|at| at.elapsed() < CONNECT_BACKOFF);
            let (reserved, probe) = if backoff || state.held(open).is_some() {
                (0, None)
            } else {
                let want = connections.min(self.limit(&state)).saturating_sub(open);
                state.take_dials(want, Instant::now())
            };
            state.reserve(reserved);
            drop(state);
            (reserved, probe)
        };
        let (reserved, probe) = reserved;
        // Dropping a new connection's load leaves it idle in the pool.
        join_all(
            (0..reserved)
                .map(|i| self.open(self.slot(probe.filter(|_| i == 0)), None, None, false)),
        )
        .await;
    }

    /// Ends every connection now, abandoning the requests on them.
    pub fn abort(&self) {
        let workers = std::mem::take(&mut self.lock().workers);
        for worker in workers {
            worker.task.abort();
        }
    }

    /// Closes connections with no request on them.
    pub(crate) fn close_idle(&self) {
        self.lock()
            .workers
            .retain(|w| !w.tx.is_closed() && w.load.load(Ordering::Relaxed) > 0);
    }

    /// Lets go of every connection: each says QUIT once its requests are answered.
    pub(crate) fn close(&self) {
        let mut state = self.lock();
        state.closing = true;
        state.workers.clear();
        drop(state);
        self.changed.notify_waiters();
    }

    /// [`close`](Self::close), and stops connects still resolving, connecting or
    /// negotiating with a proxy; a handshake that reached the provider finishes and
    /// says QUIT. For a route that must open no more sockets.
    pub(crate) fn retire(&self) {
        self.close();
        self.retired.cancel();
    }

    /// Closed: it takes no new requests.
    pub(crate) fn is_closing(&self) -> bool {
        self.retired.is_cancelled() || self.lock().closing
    }

    /// Why the last connect failed while none was open; `None` once one opens.
    #[must_use]
    pub fn connect_error(&self) -> Option<Arc<str>> {
        self.lock().connect_error.clone()
    }

    /// Why new connects wait, while they do.
    #[must_use]
    pub fn paused(&self) -> Option<Paused> {
        self.lock().pause.as_ref().map(|pause| Paused {
            kind: pause.kind,
            retry_in: pause.until.saturating_duration_since(Instant::now()),
            reason: Arc::clone(&pause.reason),
        })
    }

    /// A pause ended and its probe is not yet sent. The probe goes first on its level,
    /// or a peer serving every request keeps it from ever being sent.
    pub(crate) fn probe_due(&self) -> bool {
        self.lock().probe_due(Instant::now())
    }

    /// Whether requests skip this provider: new connects wait and none is open.
    pub(crate) fn blocked(&self) -> bool {
        let state = self.lock();
        !state.may_dial(Instant::now()) && state.live() == 0
    }

    /// Tries a login now, as the next probe of a paused provider would, and ends the
    /// pause when it works. Joins a probe or retry already running rather than send
    /// another. `Ok` once a connection is open; else why none could be.
    pub async fn retry(&self) -> Result<(), Arc<str>> {
        let mut joined = false;
        loop {
            let mut changed = pin!(self.changed.notified());
            changed.as_mut().enable();
            let probe = {
                let mut state = self.lock();
                if state.closing || self.retired.is_cancelled() {
                    return Err("The provider settings changed; try again.".into());
                }
                state.workers.retain(|w| !w.tx.is_closed());
                if !state.workers.is_empty() {
                    return Ok(());
                }
                let probing = state.pause.as_ref().is_some_and(|p| p.probing.is_some());
                let busy =
                    probing || state.retrying > 0 || state.slots >= self.config.max_connections;
                if joined && !busy {
                    // The probe this joined ended without opening a connection.
                    return Err(state
                        .connect_error
                        .clone()
                        .unwrap_or_else(|| "The provider could not be reached.".into()));
                }
                if busy {
                    joined = true;
                    None
                } else {
                    let now = Instant::now();
                    if let Some(pause) = &mut state.pause {
                        pause.until = pause.until.min(now);
                    }
                    let (reserved, probe) = state.take_dials(1, now);
                    state.reserve(reserved);
                    state.retrying += 1;
                    drop(state);
                    Some(probe)
                }
            };
            let Some(probe) = probe else {
                tokio::select! {
                    () = changed => {},
                    () = self.retired.cancelled() => {},
                }
                continue;
            };
            let _retrying = Retrying(self);
            return match self.open(self.slot(probe), None, None, false).await {
                Ok(Some(_)) => Ok(()),
                Ok(None) => Err(self
                    .connect_error()
                    .unwrap_or_else(|| "The provider refused the connection.".into())),
                Err(
                    Failure::Connect(error)
                    | Failure::Route(error)
                    | Failure::Paused(error)
                    | Failure::Request(error),
                ) => Err(error.connect_problem().into()),
            };
        }
    }

    /// Ends a pause now, so the next connect is its probe.
    #[cfg(test)]
    pub(crate) fn lapse_pause(&self) {
        if let Some(pause) = &mut self.lock().pause {
            pause.until = Instant::now();
        }
    }

    pub(crate) fn occupied(&self) -> usize {
        self.lock().slots
    }

    pub(crate) const fn max_connections(&self) -> usize {
        self.config.max_connections
    }

    pub(crate) const fn min_connections(&self) -> usize {
        self.config.min_connections
    }

    /// Whether the endpoint's [`Usage`](crate::vendor::nntp::Usage) reached its cap.
    #[must_use]
    pub fn exhausted(&self) -> bool {
        self.endpoint.usage().is_some_and(|u| u.exhausted())
    }

    pub(crate) const fn pipeline_depth(&self) -> usize {
        self.config.pipeline_depth
    }

    /// Download slots one request holds: one per started MB of article, up to the pipeline
    /// depth, so large articles keep about one connection's worth of bytes in flight each
    /// (a seek then waits behind less) while small ones still pipeline.
    fn weight(&self, size: Option<u32>) -> usize {
        const UNIT: u32 = 1_000_000;
        size.map_or(1, |size| {
            if self.weight_large && size >= LARGE_ARTICLE {
                return self.config.pipeline_depth;
            }
            (size.div_ceil(UNIT) as usize).clamp(1, self.config.pipeline_depth)
        })
    }

    /// Whether a playback hedge of `size` bytes would get a permit and an idle or new
    /// connection right now. A snapshot, not a reservation.
    pub(crate) fn can_hedge(&self, size: u32) -> bool {
        if !self.downloads.can_acquire_priority(self.weight(Some(size))) {
            return false;
        }
        let state = self.lock();
        if state.closing {
            return false;
        }
        let idle = state
            .workers
            .iter()
            .any(|w| !w.tx.is_closed() && w.load.load(Ordering::Relaxed) == 0);
        let open = state.slots;
        let backed_off = open == 0
            && state
                .failed_at
                .is_some_and(|at| at.elapsed() < CONNECT_BACKOFF);
        let spare = open < self.limit(&state)
            && !backed_off
            && state.held(open).is_none()
            && state.may_dial(Instant::now());
        drop(state);
        idle || spare
    }

    /// Download permits not in use, across every pool sharing them.
    pub(crate) fn free_permits(&self) -> usize {
        self.downloads.available_permits()
    }

    /// Download permits in all, across every pool sharing them.
    pub(crate) fn total_permits(&self) -> usize {
        self.downloads.total_permits()
    }

    /// The budget this pool shares with the others.
    pub(crate) const fn downloads(&self) -> &Arc<Downloads> {
        &self.downloads
    }

    /// Requests per mille of capacity. Playback includes requests still awaiting
    /// admission and uses the throttled limit.
    pub(crate) fn busy_permille(&self, warming: bool) -> usize {
        let (capacity, pending) = if warming {
            (self.config.max_connections * self.config.pipeline_depth, 0)
        } else {
            let state = self.lock();
            (
                self.limit(&state) * self.config.pipeline_depth,
                self.stream_waiting.load(Ordering::Relaxed),
            )
        };
        self.busy().saturating_add(pending).saturating_mul(1000) / capacity
    }

    /// Effective connection capacity, occupied request slots and physical warming
    /// requests. Tickets keep abandoned drains counted until transport completion.
    pub(crate) fn warming_capacity(&self) -> (usize, usize, usize, bool) {
        let state = self.lock();
        let limit = self.limit(&state);
        drop(state);
        (
            limit,
            self.busy.load(Ordering::Relaxed),
            self.warm_busy.load(Ordering::Relaxed),
            self.downloads.pressured(),
        )
    }

    /// Requests in flight or queued on a connection.
    pub(crate) fn busy(&self) -> usize {
        self.busy.load(Ordering::Relaxed)
    }

    /// Open connections.
    pub(crate) fn live(&self) -> usize {
        let state = self.lock();
        state.slots - state.connecting
    }

    /// Connection tasks taking requests, and how many of them have none.
    pub(crate) fn connections(&self) -> (usize, usize) {
        let state = self.lock();
        let open = state.workers.iter().filter(|w| !w.tx.is_closed());
        let idle = open
            .clone()
            .filter(|w| w.load.load(Ordering::Relaxed) == 0)
            .count();
        let open = open.count();
        drop(state);
        (open, idle)
    }

    /// Whether a connection ever opened, and why the last connect failed while none was
    /// open (cleared when one opens).
    pub(crate) fn connect_status(&self) -> (bool, Option<Arc<str>>) {
        let state = self.lock();
        (state.connected, state.connect_error.clone())
    }

    /// Open connections, and connects in progress.
    pub(crate) fn links(&self) -> (Vec<ConnectionStats>, usize) {
        let state = self.lock();
        let links = state
            .workers
            .iter()
            .filter(|w| !w.tx.is_closed())
            .map(|w| w.link.view(w.load.load(Ordering::Relaxed)))
            .collect();
        let connecting = state.connecting;
        drop(state);
        (links, connecting)
    }

    /// [`body`](Self::body) or [`stat`](Self::stat) for a validated message-id.
    #[allow(clippy::significant_drop_tightening)] // False positive: the permit moves into the ticket.
    pub(crate) async fn fetch(
        &self,
        command: Command,
        message_id: &str,
        tag: &Tag,
    ) -> Result<Option<Body>, Failure> {
        let (mut failed, mut unanswered) = (0, 0);
        let mut attempt_from = tag.stages.as_ref().map(StageClock::attempt_from);
        let provider = tag.provider;
        let stream = tag.workload == Workload::Stream;
        // Shared by retries; only admission waits spend it, not transfers.
        let mut budget = self.stream_wait;
        let _present = match tag.workload {
            Workload::Stream => Some(Present::start(self, false)),
            Workload::Cache | Workload::Import => Some(Present::start(self, true)),
            _ => None,
        };
        let viewers = self.downloads.viewers();
        let _viewing =
            matches!(tag.workload, Workload::Stream | Workload::Cache).then(|| viewers.enter());
        let held_back = !tag.light && tag.workload.rank().is_some_and(|rank| rank > 0);
        let lane = if stream {
            tag.lane.or(Some(Lane::STREAM))
        } else {
            tag.lane
        };
        loop {
            // Waits holding no download slot: a slot parked here is one a cache reader,
            // the very work being waited for, could never get.
            if held_back {
                viewers.clear().await;
            }
            let stream_waiting = stream.then(|| Load::acquire(&self.stream_waiting));
            let admitted = tokio::time::Instant::now();
            let deadline = stream.then(|| admitted + budget);
            let weight = self.weight(tag.probe.as_ref().map(|probe| probe.size).or_else(|| {
                tag.expected
                    .decoded_len
                    .map(|len| u32::try_from(len).unwrap_or(u32::MAX))
            }));
            let reader = tag.probe.as_ref().map_or(0, |probe| probe.reader);
            let fresh = tag.fresh.then(|| {
                let wait_limit = if tag.avoid_connection.is_some() {
                    FRESH_FALLBACK_WAIT
                } else {
                    FRESH_IDLE_WAIT
                }
                .min(self.endpoint.timeout() / 2);
                Fresh {
                    avoid: tag.avoid_connection,
                    fallback_at: admitted + wait_limit,
                }
            });
            // Keep the reservation alive across pre-wait, permit acquisition and worker
            // selection so regular requests yield the last idle socket to this hedge.
            let fresh_guard = fresh.map(|fresh| FreshWaiter::enter(self, fresh.avoid));
            // Fresh hedges wait for an idle/spare socket (or their short fallback
            // window) before taking a global download permit, so they never starve
            // active streams while waiting.
            if let Some(fresh) = fresh {
                self.wait_fresh_ready(fresh, deadline, lane).await?;
            }
            // A route change retires this pool while the request waits for a slot in its
            // old queue; it leaves at once so the client moves it to the new pools.
            let acquire = async {
                tokio::select! {
                    biased;
                    () = self.retired.cancelled() => None,
                    permit = async {
                        if fresh.is_some() {
                            self.downloads.acquire_priority(weight).await
                        } else {
                            self.downloads.acquire_for(tag.workload, weight, reader).await
                        }
                    } => permit,
                }
            };
            let download = if tag.light {
                drop(acquire);
                Permit::none()
            } else {
                match deadline {
                    Some(deadline) => tokio::time::timeout_at(deadline, acquire)
                        .await
                        .map_err(|_| Failure::Request(Error::Unavailable))?,
                    None => acquire.await,
                }
                .ok_or(Failure::Request(Error::Closed))?
            };
            let held = Held::count(tag.probe.as_ref(), &download);
            let permitted = Instant::now();
            tag.step(Step::Permitted { provider });
            let parked = match tag.workload {
                Workload::Stream => Some(Load::watched(&self.stream_parked, &self.changed)),
                Workload::Cache | Workload::Import => {
                    Some(Load::watched(&self.cache_parked, &self.changed))
                }
                _ => None,
            };
            let mut flight = if tag.workload == Workload::Cache {
                let size = tag.probe.as_ref().map(|probe| u64::from(probe.size));
                Flight::of(
                    &self.pace,
                    size.or(tag.expected.decoded_len).unwrap_or(0),
                    lane.map_or(0, |lane| lane.0),
                )
            } else {
                Flight::default()
            };
            let picked = if tag.light {
                let (tx, load, ahead, connection) = self.light_worker().await?;
                let taken = Taken {
                    opened: None,
                    warm: false,
                    wanted: None,
                };
                Some((tx, load, ahead, connection, taken))
            } else {
                self.select(tag.workload, fresh, deadline, lane, &mut flight)
                    .await?
            };
            drop(parked);
            drop(fresh_guard);
            let Some((tx, load, ahead, connection, taken)) = picked else {
                continue;
            };
            flight.assign();
            let Taken {
                opened,
                warm,
                wanted: _wanted,
            } = taken;
            if stream {
                self.keep_warm();
            }
            // Withdrawn while it waited: someone else asks for the article instead.
            if tag
                .probe
                .as_ref()
                .and_then(|probe| probe.wait.as_ref())
                .is_some_and(|wait| !wait.send())
            {
                return Err(Failure::Request(Error::Unavailable));
            }
            budget = budget.saturating_sub(admitted.elapsed());
            tag.step(Step::Connected {
                provider,
                ahead: u16::try_from(ahead).unwrap_or(u16::MAX),
                connection,
            });
            let trace = tag
                .stages
                .as_ref()
                .zip(attempt_from)
                .and_then(|(clock, from)| {
                    RequestTrace::assign(
                        clock,
                        tag.workload,
                        Assigned {
                            attempt_from: from,
                            permitted,
                            ahead,
                            connection,
                            provider,
                            opened,
                            warm,
                            load: stream.then(|| self.load_at_assign()),
                        },
                    )
                });
            let ticket = Ticket {
                _flight: flight,
                _held: held,
                _download: download,
                _load: load,
                _busy: Load::acquire(&self.busy),
                _warm: (tag.workload == Workload::Warm).then(|| Load::acquire(&self.warm_busy)),
            };
            drop(stream_waiting);
            if tag.fresh
                && let Some(stats) = &tag.stats
            {
                stats.hedged();
            }
            let request = Request {
                command,
                message_id: message_id.to_owned(),
                reply: None,
                tag: tag.clone(),
                started: Instant::now(),
                recorded: false,
                trace,
                _ticket: ticket,
            };
            match dispatch(&tx, request).await {
                // Playback fails over to the next provider rather than wait out another stall.
                Some(Err(Error::Timeout)) if stream => {
                    return Err(Failure::Request(Error::Timeout));
                }
                // A 400 ends the session (RFC 3977 §3.2.1); the server closes after it. A
                // wrong article retires a connection out of step; another one answers.
                Some(Err(
                    Error::Closed
                    | Error::Io(_)
                    | Error::Timeout
                    | Error::WrongArticle
                    | Error::Status { code: 400, .. },
                )) if failed < MAX_RETRIES => {
                    failed += 1;
                }
                Some(result) => return result.map_err(Failure::Request),
                None if unanswered < MAX_UNANSWERED => unanswered += 1,
                None => return Err(Failure::Request(Error::Closed)),
            }
            attempt_from = tag.stages.is_some().then(Instant::now);
        }
    }

    /// Opens connections until a seek's share sits idle, so the next seek skips the
    /// handshakes, which cost several round trips.
    fn keep_warm(&self) {
        let reserved = {
            let mut state = self.lock();
            if state.closing || self.retired.is_cancelled() {
                return;
            }
            state.workers.retain(|w| !w.tx.is_closed());
            let open = state.slots;
            let limit = self.limit(&state);
            if state.held(open).is_some() {
                return;
            }
            let idle = state
                .workers
                .iter()
                .filter(|w| w.load.load(Ordering::Relaxed) == 0)
                .count();
            let want = seek_connections(limit)
                .saturating_sub(idle + state.connecting)
                .min(limit.saturating_sub(open))
                .min(self.account.available_permits());
            let (reserved, probe) = state.take_dials(want, Instant::now());
            state.reserve(reserved);
            (reserved, probe)
        };
        let (reserved, probe) = reserved;
        for i in 0..reserved {
            let open = self.open(self.slot(probe.filter(|_| i == 0)), None, None, false);
            tokio::spawn(async move {
                let _ = open.await;
            });
        }
    }

    fn load_at_assign(&self) -> LoadAtAssign {
        let busy_connections = self
            .lock()
            .workers
            .iter()
            .filter(|w| w.load.load(Ordering::Relaxed) > 0)
            .count();
        let (pace_in_flight, pace_bound) = self.pace.during_seek();
        LoadAtAssign {
            busy_connections,
            requests_in_flight: self.busy(),
            pace_in_flight,
            pace_bound,
        }
    }

    /// Waits (without holding a download permit) until an idle or spare non-avoided
    /// socket is available for a `fresh` hedge, or until `fresh.fallback_at` elapses so
    /// the hedge can pipeline on a healthy fallback socket. If no healthy fallback exists
    /// (including when a peer handshake hangs past `PEER_CONNECT_PATIENCE`), fails as
    /// [`Error::Unavailable`] so the client can try the next provider.
    async fn wait_fresh_ready(
        &self,
        fresh: Fresh,
        deadline: Option<tokio::time::Instant>,
        lane: Option<Lane>,
    ) -> Result<(), Failure> {
        let mut peer_wait_since: Option<tokio::time::Instant> = None;
        let peer_patience = PEER_CONNECT_PATIENCE.min(self.endpoint.timeout() / 2);
        let stall_age = STALL_SUSPECT_AGE
            .min(self.endpoint.timeout() / 2)
            .max(Duration::from_millis(1));
        loop {
            let mut changed = pin!(self.changed.notified());
            changed.as_mut().enable();
            let now = tokio::time::Instant::now();
            let peer_expired = peer_wait_since.is_some_and(|since| now >= since + peer_patience);
            let (held, peer_wake) = {
                let mut state = self.lock();
                if state.closing || self.retired.is_cancelled() {
                    return Err(Failure::Request(Error::Closed));
                }
                state.workers.retain(|w| !w.tx.is_closed());
                let open = state.slots;
                let limit = self.limit(&state);
                let held = state.held(open);
                let dial = state.may_dial(Instant::now());
                let spare = open < limit && held.is_none() && dial;
                let idle = state
                    .workers
                    .iter()
                    .any(|w| w.load.load(Ordering::Relaxed) == 0 && fresh.avoid != Some(w.link.id));
                if idle || spare {
                    return Ok(());
                }
                if deadline.is_some_and(|d| now >= d) {
                    return Err(Failure::Request(Error::Unavailable));
                }
                if !dial && state.workers.is_empty() {
                    return Err(Failure::Paused(Error::Unavailable));
                }
                if open == 0
                    && state
                        .failed_at
                        .is_some_and(|at| at.elapsed() < CONNECT_BACKOFF)
                {
                    return Err(if state.route_failed {
                        Failure::Route(Error::Unavailable)
                    } else {
                        Failure::Connect(Error::Unavailable)
                    });
                }
                let n = state.workers.len();
                let has_fallback = state.workers.iter().any(|w| {
                    in_lane(w, lane) && fresh_fallback_candidate(w, n, fresh.avoid, stall_age)
                });
                if now >= fresh.fallback_at && has_fallback {
                    return Ok(());
                }
                // Tired of a hanging peer connect with no healthy socket to fall back
                // on: fail over now, even before the fallback timer.
                if !has_fallback
                    && (peer_expired || (now >= fresh.fallback_at && state.connecting == 0))
                {
                    return Err(Failure::Request(Error::Unavailable));
                }
                let peer_wake = if state.connecting > 0 && !peer_expired {
                    let since = *peer_wait_since.get_or_insert(now);
                    Some(since + peer_patience)
                } else {
                    None
                };
                drop(state);
                (held, peer_wake)
            };
            let wake = [
                (now < fresh.fallback_at).then_some(fresh.fallback_at),
                peer_wake,
                held.map(tokio::time::Instant::from),
                deadline,
            ]
            .into_iter()
            .flatten()
            .min();
            let changed = async {
                tokio::select! {
                    () = changed => {},
                    () = self.retired.cancelled() => {},
                }
            };
            if let Some(until) = wake {
                let _ = tokio::time::timeout_at(until, changed).await;
            } else {
                changed.await;
            }
        }
    }

    /// An idle connection, else a new one while the limit allows, else the least loaded;
    /// with the requests already on it and its id. A `stream` request that tires of a
    /// connect leaves it running in its own task and pipelines on a live connection
    /// instead. A `fresh` request prefers an idle connection it does not avoid and falls
    /// back to the least-loaded healthy one of its lane once `fresh.fallback_at` passes,
    /// never a suspected-stalled one, nor the only busy one when `avoid` is unknown; with
    /// no such connection it fails over once it tires of a connect.
    /// For limits of four or more, background work leaves one idle or unopened slot for
    /// playback and waits for pending connections before pipelining. While playback is
    /// active or lingering, background work leaves playback the connections it holds plus
    /// [`STREAM_SPARE`], never pipelines behind playback, and takes no connection at all
    /// while playback waits for one. Work below cache is bounded the same way by an active
    /// cache reader, with [`CACHE_SPARE`], and leaves it a headroom slot of its own.
    /// Past the admission `deadline` it fails as [`Error::Unavailable`], except that a
    /// cold connect it started itself runs on, so a hung provider is blamed for it.
    async fn select(
        &self,
        workload: Workload,
        fresh: Option<Fresh>,
        deadline: Option<tokio::time::Instant>,
        lane: Option<Lane>,
        flight: &mut Flight,
    ) -> Result<Option<Picked>, Failure> {
        let stream = workload == Workload::Stream;
        let outranked = workload.rank().is_some_and(|rank| rank > 0);
        let cached = workload.rank() == Some(0) && lane.is_some();
        let viewers = self.downloads.viewers();
        let (mut impatient, mut first) = (false, true);
        let mut peer_wait_since: Option<tokio::time::Instant> = None;
        let peer_patience = PEER_CONNECT_PATIENCE.min(self.endpoint.timeout() / 2);
        let stall_age = STALL_SUSPECT_AGE
            .min(self.endpoint.timeout() / 2)
            .max(Duration::from_millis(1));
        let is_fresh = fresh.is_some();
        let avoid_connection = fresh.and_then(|fresh| fresh.avoid);
        let mut lane_waiting = None;
        let reader = lane.map_or(0, |lane| lane.0);
        let mut turn = if workload == Workload::Cache {
            Some(self.cache_turns.take(reader).await)
        } else {
            None
        };
        loop {
            let viewer_arrived = viewers.changed();
            let mut viewer_arrived = pin!(viewer_arrived);
            viewer_arrived.as_mut().enable();
            if outranked && viewers.demanded() {
                return Ok(None);
            }
            let now = tokio::time::Instant::now();
            // A spent budget still takes a connection that is free right away.
            if !std::mem::take(&mut first) && deadline.is_some_and(|deadline| now >= deadline) {
                return Err(Failure::Request(Error::Unavailable));
            }
            if peer_wait_since.is_some_and(|since| now >= since + peer_patience) {
                impatient = true;
            }
            let fallback_armed = fresh.is_some_and(|fresh| now >= fresh.fallback_at);
            let mut changed = pin!(self.changed.notified());
            changed.as_mut().enable();
            let (reserved, live, usable_live, rerun, held, peer_wake) = {
                let mut state = self.lock();
                if state.closing || self.retired.is_cancelled() {
                    return Err(Failure::Request(Error::Closed));
                }
                state.workers.retain(|w| !w.tx.is_closed());
                let open = state.slots;
                let limit = self.limit(&state);
                let held = state.held(open);
                let dial = state.may_dial(Instant::now());
                let headroom = match workload.rank() {
                    None => 0,
                    Some(_) if limit < STREAM_HEADROOM_MIN_CONNECTIONS => 0,
                    Some(rank) if rank > 0 && limit >= CACHE_HEADROOM_MIN_CONNECTIONS => 2,
                    // A reader's first request may take all but one free slot, so several
                    // readers starting together still leave a seek a connection.
                    Some(_) if workload == Workload::Cache => {
                        // A connect in progress counts: a burst of read-ahead would otherwise
                        // see nothing busy yet and open every slot.
                        let reading = state.connecting > 0
                            || state.workers.iter().any(|w| {
                                w.load.load(Ordering::Relaxed) > 0
                                    && lane.is_none_or(|l| {
                                        w.cached.load(Ordering::Relaxed)
                                            && w.lane.load(Ordering::Relaxed) == l.0
                                    })
                            });
                        let most = seek_connections(limit);
                        let parked = self.stream_parked.load(Ordering::Relaxed);
                        parked + if reading { most } else { most.min(1) }
                    }
                    Some(_) => 1,
                };
                let hold_headroom = headroom > 0 && {
                    let idle = state
                        .workers
                        .iter()
                        .filter(|worker| worker.load.load(Ordering::Relaxed) == 0)
                        .count();
                    idle + limit.saturating_sub(open) <= headroom
                };
                let at = Instant::now();
                let streaming = !stream && state.streams.active(at);
                let caching = outranked && state.caches.active(at);
                let linger = [
                    state.streams.lingering(at).filter(|_| !stream),
                    state.caches.lingering(at).filter(|_| outranked),
                ]
                .into_iter()
                .flatten()
                .min();
                let bounded = streaming || caching;
                let busy = |worker: &Worker| worker.load.load(Ordering::Relaxed) > 0;
                let playing =
                    |worker: &Worker| worker.lane.load(Ordering::Relaxed) == Lane::STREAM.0;
                let caches = |worker: &Worker| worker.cached.load(Ordering::Relaxed);
                let background = |worker: &&Worker| {
                    busy(worker) && !playing(worker) && !(caching && caches(worker))
                };
                // Connections this work holds, and may hold besides the reserves above it.
                let share = bounded.then(|| {
                    let held = |class: &dyn Fn(&Worker) -> bool| {
                        state.workers.iter().filter(|w| busy(w) && class(w)).count()
                    };
                    let stream_reserve = if streaming {
                        let most = if workload == Workload::Cache {
                            seek_connections(limit)
                        } else {
                            limit / 4
                        };
                        (held(&playing) + STREAM_SPARE).min(most)
                    } else {
                        0
                    };
                    let cache_reserve = if caching {
                        (held(&caches) + CACHE_SPARE).min(limit * 3 / 4)
                    } else {
                        usize::from(outranked && limit >= CACHE_HEADROOM_MIN_CONNECTIONS)
                    };
                    let busy = state.workers.iter().filter(background).count();
                    let room = limit.saturating_sub(stream_reserve + cache_reserve);
                    // Connections split one line evenly, so a running seek's share of it
                    // is set by how many flows run beside it.
                    let room = if outranked && streaming && viewers.holding() {
                        room.min(limit / 2)
                    } else {
                        room
                    };
                    (busy + state.connecting, room)
                });
                // Over its share, background work lets connections drain for playback.
                let starved = streaming
                    && workload != Workload::Cache
                    && self.stream_parked.load(Ordering::Relaxed) > 0
                    || share.is_some_and(|(busy, room)| busy > room);
                // Below cache work, background work lets connections drain for a waiting
                // cache request, which never pipelines behind it.
                let yielding = outranked && self.cache_parked.load(Ordering::Relaxed) > 0;
                let capped = starved || share.is_some_and(|(busy, room)| busy >= room);
                // With the account's connections all in use a connect only waits out its timeout,
                // while the request could be running on a connection this pool already has.
                let account_free = state.workers.is_empty() || self.account.available_permits() > 0;
                let spare = open < limit
                    && !hold_headroom
                    && !capped
                    && !yielding
                    && held.is_none()
                    && account_free
                    && dial;
                let live = !state.workers.is_empty();
                let own_depth = if outranked && limit >= CACHE_HEADROOM_MIN_CONNECTIONS {
                    YIELD_DEPTH.min(self.config.pipeline_depth)
                } else {
                    self.config.pipeline_depth
                };
                // What runs beside a viewer stays one body deep, so it drains fast when they
                // need the line.
                let room_beside = if outranked && viewers.holding() {
                    1
                } else {
                    own_depth
                };
                let depth_capped = own_depth < self.config.pipeline_depth;
                // The connections this job has work on, and its even share of them.
                let share_of = |state: &State, lane: Lane| {
                    let job = |w: &&Worker| busy(w) && !playing(w) && !caches(w);
                    let mut jobs = self.lanes_waiting.lanes();
                    jobs.push(lane.0);
                    let mut mine = 0;
                    for w in state.workers.iter().filter(job) {
                        let id = w.lane.load(Ordering::Relaxed);
                        mine += usize::from(id == lane.0);
                        jobs.push(id);
                    }
                    jobs.sort_unstable();
                    jobs.dedup();
                    (mine, (limit.saturating_sub(headroom) / jobs.len()).max(1))
                };
                let sharing = lane.filter(|_| depth_capped && outranked);
                // Counted past its share, a job's own backlog would hold back every job,
                // itself included.
                if lane_waiting.is_some()
                    && sharing
                        .map(|lane| share_of(&state, lane))
                        .is_none_or(|(mine, share)| mine >= share)
                {
                    lane_waiting = None;
                }
                let lets_lane_in = sharing
                    .filter(|&lane| self.lanes_waiting.any_but(lane))
                    .map(|lane| share_of(&state, lane))
                    .is_some_and(|(mine, share)| mine > share);
                let cache_room = cache_depth(limit, self.config.pipeline_depth);
                let paced = workload == Workload::Cache && self.pace.full(streaming, reader);
                let spare = spare && !paced && !lets_lane_in;
                let moved = |worker: &Worker| worker.link.since_body();
                let is_warm = |worker: &Worker| {
                    worker
                        .link
                        .since_traffic()
                        .is_some_and(|age| age <= WARM_WITHIN)
                };
                // A cold idle connection costs a seek about six round trips; the rest of one
                // body on a warm connection costs less. Only a body someone still wants
                // counts: an abandoned one may be followed by nothing but its own drain.
                let n = state.workers.len();
                let usable_live = if let Some(fresh) = fresh {
                    state.workers.iter().any(|w| {
                        in_lane(w, lane) && fresh_fallback_candidate(w, n, fresh.avoid, stall_age)
                    })
                } else {
                    live
                };
                let avoided = |w: &Worker| avoid_connection == Some(w.link.id);
                // Only for a waiting hedge that can use the last idle socket: one that
                // avoids it leaves it to ordinary requests.
                let reserve_for_fresh = !is_fresh && n > 1 && {
                    let mut idle = state.workers.iter().filter(|w| !busy(w));
                    idle.next().is_some_and(|last| {
                        idle.next().is_none()
                            && state
                                .fresh_waiters
                                .iter()
                                .any(|&avoid| avoid != Some(last.link.id))
                    })
                };
                let warm_path = stream
                    .then(|| {
                        let free = state
                            .workers
                            .iter()
                            .filter(|w| !busy(w) && is_warm(w))
                            .filter(|w| !avoided(w) && !reserve_for_fresh)
                            .min_by_key(|w| (!w.link.kept(), w.link.since_traffic()));
                        let behind_one = || {
                            state
                                .workers
                                .iter()
                                .filter(|w| !is_fresh && is_warm(w))
                                .filter(|w| !w.link.is_suspected_stalled(stall_age))
                                .filter(|w| w.load.load(Ordering::Relaxed) == 1)
                                .filter(|w| w.wanted.load(Ordering::Relaxed) == 1)
                                .filter(|w| caches(w) || playing(w))
                                .min_by_key(|w| w.link.body_left())
                        };
                        free.or_else(behind_one)
                    })
                    .flatten();
                if let Some(w) = warm_path {
                    flight.charge();
                    let ahead = w.load.load(Ordering::Relaxed);
                    if let Some(lane) = lane {
                        w.lane.store(lane.0, Ordering::Relaxed);
                    }
                    w.cached.store(false, Ordering::Relaxed);
                    return Ok(Some((
                        w.tx.clone(),
                        Load::watched(&w.load, &self.changed),
                        ahead,
                        w.link.id,
                        Taken {
                            opened: None,
                            warm: true,
                            wanted: Some(Load::acquire(&w.wanted)),
                        },
                    )));
                }
                let start = state.next_pick;
                let candidate = |evicting: bool| {
                    state
                        .workers
                        .iter()
                        .enumerate()
                        .filter(|_| !paced && !lets_lane_in)
                        .filter(|(_, worker)| {
                            stream
                                || !worker.link.kept()
                                || (evicting && worker.load.load(Ordering::Relaxed) == 0)
                        })
                        .filter(|(_, worker)| {
                            !(outranked && depth_capped)
                                || worker.load.load(Ordering::Relaxed) < own_depth
                        })
                        .filter(|(_, worker)| {
                            let load = worker.load.load(Ordering::Relaxed);
                            !bounded
                                || (load == 0 && !capped)
                                || (!starved && load < room_beside && background(worker))
                        })
                        .filter(|_| !yielding)
                        // A cache reader past a full pipeline parks instead, so work below it
                        // yields connections and its read-ahead spreads over them.
                        .filter(|(_, worker)| {
                            workload != Workload::Cache
                                || worker.load.load(Ordering::Relaxed) < cache_room
                        })
                        .filter(|(_, worker)| {
                            !hold_headroom || worker.load.load(Ordering::Relaxed) > 0
                        })
                        .filter(|(_, worker)| {
                            lane.is_none_or(|lane| {
                                worker.load.load(Ordering::Relaxed) == 0
                                    || worker.lane.load(Ordering::Relaxed) == lane.0
                            })
                        })
                        // Cache-ahead reuses what moved data last, which keeps a few warm. Other
                        // work keeps its order: a job's lane needs the rest to drain in turn.
                        // Playback rotates among equals, so one bad connection is not every
                        // read's first pick.
                        .min_by_key(|&(i, w)| {
                            let load = w.load.load(Ordering::Relaxed);
                            let coldness = (workload == Workload::Cache)
                                .then(|| moved(w).unwrap_or(Duration::MAX))
                                .unwrap_or_default();
                            let turn = if stream { (i + n - start % n) % n } else { i };
                            (
                                avoided(w),
                                w.link.is_suspected_stalled(stall_age),
                                reserve_for_fresh && load == 0,
                                load,
                                coldness,
                                turn,
                            )
                        })
                };
                // Kept connections are a seek's first choice, never a reason for work to
                // wait when a throttled pool has nothing else.
                let best = candidate(false).or_else(|| {
                    (!spare && state.connecting == 0)
                        .then(|| candidate(true))
                        .flatten()
                });
                let reserved = match best {
                    // Spread before pipelining: providers cap bandwidth per connection,
                    // and a slot still connecting is idle soon (a cold start's prewarm).
                    Some((index, w))
                        if (!hold_headroom && !busy(w) && !avoided(w))
                            || (!is_fresh && (impatient || (!spare && state.connecting == 0)))
                            || (fallback_armed
                                && (impatient || !spare)
                                && fresh.is_some_and(|fresh| {
                                    in_lane(w, lane)
                                        && fresh_fallback_candidate(w, n, fresh.avoid, stall_age)
                                })) =>
                    {
                        flight.charge();
                        let ahead = w.load.load(Ordering::Relaxed);
                        let warm = is_warm(w);
                        // An unscoped caller makes the connection mixed until idle;
                        // scoped callers may not pipeline behind that unknown work.
                        if ahead == 0 || lane.is_none() {
                            w.lane
                                .store(lane.map_or(0, |lane| lane.0), Ordering::Relaxed);
                            w.cached.store(cached, Ordering::Relaxed);
                        }
                        let chosen = (
                            w.tx.clone(),
                            Load::watched(&w.load, &self.changed),
                            ahead,
                            w.link.id,
                            Taken {
                                opened: None,
                                warm,
                                wanted: Some(Load::acquire(&w.wanted)),
                            },
                        );
                        state.next_pick = index.wrapping_add(1);
                        return Ok(Some(chosen));
                    }
                    _ if deadline.is_some_and(|deadline| now >= deadline) => {
                        return Err(Failure::Request(Error::Unavailable));
                    }
                    // Paused with nothing open: the next provider, not a wait.
                    _ if !dial && !live => return Err(Failure::Paused(Error::Unavailable)),
                    _ if open == 0
                        && state
                            .failed_at
                            .is_some_and(|at| at.elapsed() < CONNECT_BACKOFF) =>
                    {
                        return Err(if state.route_failed {
                            Failure::Route(Error::Unavailable)
                        } else {
                            Failure::Connect(Error::Unavailable)
                        });
                    }
                    _ if spare => {
                        flight.charge();
                        let (reserved, probe) = state.take_dials(1, Instant::now());
                        state.reserve(reserved);
                        Some(probe)
                    }
                    // A fresh hedge with no healthy fallback socket fails over to the
                    // next provider instead of holding a permit here: once its fallback
                    // is armed with nothing connecting, or as soon as it tires of a
                    // hanging peer connect, even before the fallback timer.
                    _ if is_fresh
                        && !usable_live
                        && (impatient || (fallback_armed && state.connecting == 0)) =>
                    {
                        return Err(Failure::Request(Error::Unavailable));
                    }
                    // Every slot is still connecting, or a fresh hedge is waiting.
                    _ => None,
                };
                if reserved.is_none()
                    && lane_waiting.is_none()
                    && let Some(lane) = sharing
                {
                    let (mine, share) = share_of(&state, lane);
                    if mine < share {
                        lane_waiting = Some(self.lanes_waiting.enter(lane));
                    }
                }
                let regrowth = state.next_growth(self.config.max_connections);
                let peer_wake = if reserved.is_none()
                    && stream
                    && !spare
                    && state.connecting > 0
                    && !impatient
                    && if is_fresh { !usable_live } else { live }
                {
                    let since = *peer_wait_since.get_or_insert(now);
                    Some(since + peer_patience)
                } else {
                    None
                };
                // The scan saw a healthy fallback socket, but the pick crossed the stall
                // threshold between the two checks: select again instead of waiting.
                let rerun = reserved.is_none() && fallback_armed && usable_live && !hold_headroom;
                drop(state);
                let beside = viewers.held_until(at).filter(|_| outranked);
                (
                    reserved,
                    live,
                    usable_live,
                    rerun,
                    held.into_iter()
                        .chain(linger)
                        .chain(beside)
                        .chain(regrowth)
                        .min(),
                    peer_wake,
                )
            };
            if rerun {
                continue;
            }
            if let Some(probe) = reserved {
                // Connects run side by side; only choosing a connection is in order.
                drop(turn.take());
                let now = tokio::time::Instant::now();
                // A fresh hedge whose live sockets are all avoided or stalled does not
                // hold its place through a hung handshake of its own. A cold pool still
                // waits, so a hung provider is blamed for it.
                let rescue = is_fresh && live && !usable_live;
                let patient = stream && (usable_live || rescue);
                // A detached connect keeps only the endpoint's own deadline.
                let until = deadline
                    .filter(|_| !patient)
                    .map(|deadline| deadline.max(now + STREAM_CONNECT_WAIT));
                let mut open = Box::pin(self.open(self.slot(probe), until, lane, cached));
                let opened = if patient {
                    let mut patience = now + STREAM_CONNECT_WAIT.min(self.endpoint.timeout() / 2);
                    if let Some(deadline) = deadline {
                        patience = patience.min(deadline);
                    }
                    if let Ok(opened) = tokio::time::timeout_at(patience, &mut open).await {
                        opened
                    } else {
                        // Joins the pool idle if it ever connects.
                        tokio::spawn(open);
                        // A rescue fails over unless a live socket recovered during the
                        // wait; then it selects again and takes that socket.
                        if rescue && !self.has_fresh_fallback(avoid_connection, stall_age, lane) {
                            return Err(Failure::Request(Error::Unavailable));
                        }
                        impatient = true;
                        continue;
                    }
                } else {
                    open.await
                };
                if let Some((tx, load, id, times, wanted)) = opened? {
                    let taken = Taken {
                        opened: Some(times),
                        warm: false,
                        wanted: Some(Load::acquire(&wanted)),
                    };
                    return Ok(Some((tx, load, 0, id, taken)));
                }
                flight.refund();
                continue;
            }
            let wake = [
                held.map(tokio::time::Instant::from),
                deadline,
                peer_wake,
                fresh.map(|fresh| fresh.fallback_at).filter(|&at| now < at),
            ]
            .into_iter()
            .flatten()
            .min();
            let mut retired = pin!(self.retired.cancelled());
            let either = poll_fn(|cx| {
                if changed.as_mut().poll(cx).is_ready()
                    || retired.as_mut().poll(cx).is_ready()
                    || (outranked && viewer_arrived.as_mut().poll(cx).is_ready())
                {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            });
            match wake {
                Some(until) => {
                    let _ = tokio::time::timeout_at(until, either).await;
                }
                None => either.await,
            }
        }
    }

    /// [`Self::select`] for unscoped playback or download work, as the tests drive it.
    #[cfg(test)]
    async fn worker(
        &self,
        stream: bool,
        fresh: Option<Fresh>,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<(mpsc::Sender<Request>, Load, usize, u32), Failure> {
        let workload = if stream {
            Workload::Stream
        } else {
            Workload::Queue
        };
        self.select(workload, fresh, deadline, None, &mut Flight::default())
            .await
            .map(|picked| {
                let (tx, load, ahead, id, _) = picked.expect("no viewer holds this back");
                (tx, load, ahead, id)
            })
    }

    /// A connection for a STAT that must answer quickly whatever else is running: the
    /// least loaded one that is not serving playback. While someone watches it opens
    /// none of its own and leaves idle connections to a waiting seek.
    async fn light_worker(&self) -> Result<(mpsc::Sender<Request>, Load, usize, u32), Failure> {
        let viewers = self.downloads.viewers();
        loop {
            let mut changed = pin!(self.changed.notified());
            changed.as_mut().enable();
            let reserved = {
                let mut state = self.lock();
                if state.closing || self.retired.is_cancelled() {
                    return Err(Failure::Request(Error::Closed));
                }
                state.workers.retain(|w| !w.tx.is_closed());
                let open = state.slots;
                let limit = self.limit(&state);
                let watching = viewers.holding();
                let load = |w: &Worker| w.load.load(Ordering::Relaxed);
                // STATs answer within a round trip, so they may use the connections kept
                // for seeks until a seek actually waits.
                let free_idle = !watching || self.stream_waiting.load(Ordering::Relaxed) == 0;
                let best = state
                    .workers
                    .iter()
                    .filter(|w| load(w) < self.config.pipeline_depth)
                    .filter(|w| load(w) == 0 || w.lane.load(Ordering::Relaxed) != Lane::STREAM.0)
                    .filter(|w| free_idle || load(w) > 0)
                    .min_by_key(|w| load(w));
                if let Some(w) = best {
                    let ahead = load(w);
                    if ahead == 0 {
                        w.lane.store(0, Ordering::Relaxed);
                        w.cached.store(false, Ordering::Relaxed);
                    }
                    return Ok((
                        w.tx.clone(),
                        Load::watched(&w.load, &self.changed),
                        ahead,
                        w.link.id,
                    ));
                }
                let dial = state.may_dial(Instant::now());
                if !dial && state.workers.is_empty() {
                    return Err(Failure::Paused(Error::Unavailable));
                }
                if open == 0
                    && state
                        .failed_at
                        .is_some_and(|at| at.elapsed() < CONNECT_BACKOFF)
                {
                    return Err(if state.route_failed {
                        Failure::Route(Error::Unavailable)
                    } else {
                        Failure::Connect(Error::Unavailable)
                    });
                }
                (dial && open < limit && (!watching || open == 0) && state.held(open).is_none())
                    .then(|| {
                        let (reserved, probe) = state.take_dials(1, Instant::now());
                        state.reserve(reserved);
                        (reserved > 0).then_some(probe)
                    })
                    .flatten()
            };
            if let Some(probe) = reserved {
                if let Some((tx, load, id, _, _)) =
                    self.open(self.slot(probe), None, None, false).await?
                {
                    return Ok((tx, load, 0, id));
                }
                continue;
            }
            let _ = tokio::time::timeout(LIGHT_RECHECK, changed).await;
        }
    }

    /// Whether a live socket could take `fresh`: any
    /// non-avoided idle socket, or a healthy busy fallback socket.
    fn has_fresh_fallback(
        &self,
        avoid: Option<u32>,
        stall_age: Duration,
        lane: Option<Lane>,
    ) -> bool {
        let mut state = self.lock();
        state.workers.retain(|w| !w.tx.is_closed());
        let n = state.workers.len();
        state.workers.iter().any(|w| {
            (w.load.load(Ordering::Relaxed) == 0 && avoid != Some(w.link.id))
                || (in_lane(w, lane) && fresh_fallback_candidate(w, n, avoid, stall_age))
        })
    }

    fn limit(&self, state: &State) -> usize {
        state.limit(self.config.max_connections)
    }

    /// `None` when the connect was refused but other connections can take the request.
    /// The connect ends by `until` or the endpoint timeout, whichever comes first.
    fn open(
        &self,
        slot: Slot,
        until: Option<tokio::time::Instant>,
        lane: Option<Lane>,
        cached: bool,
    ) -> impl Future<Output = Result<Option<Opened>, Failure>> + Send + 'static {
        let (endpoint, config) = (self.endpoint.clone(), self.config);
        let usage = endpoint.usage().cloned();
        let stats = Arc::clone(&self.stats);
        let retired = self.retired.clone();
        let account = Arc::clone(&self.account);
        let keep = Arc::clone(&self.keep);
        async move {
            let started = Instant::now();
            // Capture whether this dial is a retry within the same failure sequence after
            // a prior post-accept failure (not an unrelated TCP failure or stale backoff).
            let retry_after_reached_backoff = {
                let state = slot.lock();
                if state.closing {
                    return Err(Failure::Request(Error::Closed));
                }
                state
                    .backoff
                    .is_some_and(|b| b.reached && started >= b.until && started < b.until + b.delay)
            };
            let limit = tokio::time::Instant::now() + endpoint.timeout();
            let until = until.map_or(limit, |until| until.min(limit));
            let Ok(Ok(permit)) = tokio::time::timeout_at(until, account.acquire_owned()).await
            else {
                let others = slot.lock().workers.iter().any(|w| !w.tx.is_closed());
                drop(slot);
                return if others {
                    Ok(None)
                } else {
                    Err(Failure::Request(Error::Unavailable))
                };
            };
            let mut conn = match Connection::connect_staged_until(&endpoint, until, &retired).await
            {
                Ok(conn) => conn,
                Err((stage, error)) => {
                    let mut state = slot.lock();
                    if state.closing || retired.is_cancelled() {
                        return Err(Failure::Request(Error::Closed));
                    }
                    let live = state.workers.iter().filter(|w| !w.tx.is_closed()).count();
                    // Excludes this handshake's reservation.
                    let others = live + state.connecting - 1;
                    let now = Instant::now();
                    let (host, port) = (endpoint.host(), endpoint.port());
                    let reason = error.connect_problem();
                    let stage_label = stage.label();
                    // The shared proxy failed: it reports the outage once, for every
                    // provider, and the provider is not blamed.
                    let route = match (&error, endpoint.proxy()) {
                        (Error::Proxy(_), Some(proxy)) => {
                            proxy.failed(host, &reason);
                            true
                        }
                        _ => false,
                    };
                    // A proxy outage is not the provider's connect failure.
                    if !route {
                        stats.connect_failed();
                    }
                    // A refused login or a full connection limit with none of ours open
                    // pauses new connects.
                    let refusal = match &error {
                        Error::AuthRejected { .. } => Some(PauseKind::Login),
                        Error::ConnectionLimit { .. } => Some(PauseKind::Limit),
                        _ => None,
                    };
                    // A probe that failed for another reason, such as an unreachable
                    // server, ends the pause: that failure is reported and paced as any
                    // other connect failure, not as another refusal.
                    if refusal.is_none() && slot.probe.is_some() && !route {
                        state.pause = None;
                    }
                    // Not while another connect is in flight: it may still get in, so
                    // the last of a burst decides.
                    if let Some(kind) = refusal.filter(|_| others == 0 && !route) {
                        let (new_run, wait) = state.pause(kind, &reason, started, now);
                        state.connect_error = Some(reason.as_str().into());
                        let retry_in_s = wait.as_secs();
                        match kind {
                            PauseKind::Login if new_run => tracing::warn!(
                                host,
                                port,
                                stage = stage_label,
                                reason,
                                retry_in_s,
                                "provider refused the login; new connections wait"
                            ),
                            PauseKind::Limit if new_run => tracing::warn!(
                                host,
                                port,
                                stage = stage_label,
                                reason,
                                retry_in_s,
                                "provider has no free connection; new connections wait"
                            ),
                            _ => tracing::debug!(
                                host,
                                port,
                                stage = stage_label,
                                reason,
                                retry_in_s,
                                "provider still refuses new connections"
                            ),
                        }
                        drop(state);
                        return Err(Failure::Paused(error));
                    }
                    let result = if others == 0 {
                        // The first provider failure after a proxy outage starts its own.
                        let first = state.failed_at.replace(now).is_none() || state.route_failed;
                        state.route_failed = route;
                        if route {
                            tracing::debug!(
                                host,
                                port,
                                stage = stage_label,
                                reason,
                                "provider connect failed at the SOCKS5 proxy"
                            );
                        } else if first {
                            // Warn once per outage; retries while it lasts are debug.
                            tracing::warn!(
                                host,
                                port,
                                stage = stage_label,
                                reason,
                                "cannot connect to provider"
                            );
                        } else {
                            tracing::debug!(
                                host,
                                port,
                                stage = stage_label,
                                reason,
                                "provider connect retry failed"
                            );
                        }
                        state.connect_error = Some(reason.into());
                        Err(if route {
                            Failure::Route(error)
                        } else {
                            Failure::Connect(error)
                        })
                    } else {
                        let refusal = is_refusal(&error);
                        // A retry within the same backoff sequence after a recent
                        // post-accept failure behaves like a silent connection limit
                        // (accept-then-EOF or silent greeting), whereas a single transient
                        // blip or an old/TCP-only backoff only backs off.
                        let repeated_after_accept = stage.reached()
                            && retry_after_reached_backoff
                            && state.backoff.is_some();
                        if stage.reached() && (refusal || repeated_after_accept) {
                            // Explicitly turned away after accepting, or repeatedly dropped
                            // after backoff while other connections are live. Pace retries
                            // except on an explicit connection-limit reply (throttle governs).
                            if !matches!(error, Error::ConnectionLimit { .. }) {
                                state.back_off(started, now, true);
                            }
                            let limit = live.max(1);
                            if state
                                .throttle
                                .replace((limit, now))
                                .is_none_or(|(old, _)| old != limit)
                            {
                                tracing::warn!(
                                    host,
                                    port,
                                    connections = limit,
                                    stage = stage_label,
                                    reason,
                                    "provider refused more connections; limiting pool"
                                );
                            } else {
                                tracing::debug!(
                                    host,
                                    port,
                                    connections = limit,
                                    stage = stage_label,
                                    reason,
                                    "provider still refuses more connections"
                                );
                            }
                        } else if state.back_off(started, now, stage.reached()) && !route {
                            // All failed dials need pacing. The proxy reports its own outage.
                            tracing::warn!(
                                host,
                                port,
                                connections = live,
                                stage = stage_label,
                                reason,
                                "cannot open more connections to provider; retrying later"
                            );
                        } else {
                            tracing::debug!(
                                host,
                                port,
                                connections = live,
                                stage = stage_label,
                                reason,
                                "provider connect retry failed"
                            );
                        }
                        // A hung handshake is a provider fault the breaker must hear of.
                        match error {
                            Error::Timeout if stage.reached() => Err(Failure::Request(error)),
                            _ => Ok(None),
                        }
                    };
                    drop(state);
                    return result;
                }
            };
            conn.hold(permit);
            let times = conn.connect_times();
            {
                // A separate handle, so the guard outlives the move of `slot` into `start`.
                let shared = Arc::clone(&slot.state);
                let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
                if !state.closing && !retired.is_cancelled() {
                    state.route_failed = false;
                    if let Some(backoff) = state.backoff.take() {
                        tracing::info!(
                            host = endpoint.host(),
                            port = endpoint.port(),
                            failures = backoff.failures,
                            "provider connects work again"
                        );
                    }
                    if state.pause.take().is_some() {
                        tracing::info!(
                            host = endpoint.host(),
                            port = endpoint.port(),
                            "provider accepts new connections again"
                        );
                    }
                    let (tx, load, id, wanted) = slot.start(
                        state,
                        conn,
                        config,
                        usage,
                        endpoint.host().to_owned(),
                        lane,
                        cached,
                        keep,
                    )?;
                    return Ok(Some((tx, load, id, times, wanted)));
                }
            }
            // Shutdown won the race with the handshake. Never publish its sender.
            conn.quit().await;
            Err(Failure::Request(Error::Closed))
        }
    }

    /// Reserves nothing itself: the caller already counted the slot in `connecting`.
    /// A `probe` slot was taken by [`State::take_dials`] after a pause.
    fn slot(&self, probe: Option<u64>) -> Slot {
        Slot {
            state: Arc::clone(&self.state),
            changed: Arc::clone(&self.changed),
            connecting: true,
            probe,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // Workers hold their slot's state, so explicitly release the senders once no
        // handle is left.
        if Arc::into_inner(std::mem::take(&mut self.owners)).is_some() {
            self.close();
        }
    }
}

/// Drives every future to completion concurrently, discarding outputs.
pub(crate) async fn join_all<F: Future>(futures: impl IntoIterator<Item = F>) {
    let mut pending: Vec<Pin<Box<F>>> = futures.into_iter().map(Box::pin).collect();
    poll_fn(|cx| {
        pending.retain_mut(|future| future.as_mut().poll(cx).is_pending());
        if pending.is_empty() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

/// `None` when the connection went away before this request was answered.
async fn dispatch(tx: &mpsc::Sender<Request>, mut request: Request) -> Option<Reply> {
    let (reply, response) = oneshot::channel();
    request.reply = Some(reply);
    tx.send(request).await.ok()?;
    response.await.ok()
}

/// Requests of one ranked workload in [`Pool::fetch`]; the bound on work below them
/// lingers [`STREAM_LINGER`] after the last.
#[derive(Default)]
struct Presence {
    requests: usize,
    until: Option<Instant>,
}

impl Presence {
    fn lingering(&self, now: Instant) -> Option<Instant> {
        self.until.filter(|&until| now < until)
    }

    fn active(&self, now: Instant) -> bool {
        self.requests > 0 || self.lingering(now).is_some()
    }

    const fn leave(&mut self, until: Instant) {
        self.requests -= 1;
        self.until = Some(until);
    }
}

/// Counts one playback (or cache) request in its [`Presence`].
struct Present {
    state: Arc<Mutex<State>>,
    changed: Arc<Notify>,
    cache: bool,
}

impl Present {
    fn start(pool: &Pool, cache: bool) -> Self {
        pool.lock().presence(cache).requests += 1;
        Self {
            state: Arc::clone(&pool.state),
            changed: Arc::clone(&pool.changed),
            cache,
        }
    }
}

impl Drop for Present {
    fn drop(&mut self) {
        let until = Instant::now() + STREAM_LINGER;
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .presence(self.cache)
            .leave(until);
        // Work below parked while this request was present; from now on it waits out the
        // linger on a timer, but only if it wakes to see it.
        self.changed.notify_waiters();
    }
}

/// Parked requests by job, for [`Pool::lanes_waiting`].
#[derive(Clone)]
struct LanesWaiting {
    parked: Arc<Mutex<HashMap<u64, usize>>>,
    changed: Arc<Notify>,
}

impl LanesWaiting {
    fn new(changed: &Arc<Notify>) -> Self {
        Self {
            parked: Arc::default(),
            changed: Arc::clone(changed),
        }
    }

    fn parked(&self) -> MutexGuard<'_, HashMap<u64, usize>> {
        self.parked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn enter(&self, lane: Lane) -> LaneWaiting {
        *self.parked().entry(lane.0).or_default() += 1;
        LaneWaiting {
            lanes: self.clone(),
            lane,
        }
    }

    fn lanes(&self) -> Vec<u64> {
        self.parked().keys().copied().collect()
    }

    fn any_but(&self, lane: Lane) -> bool {
        self.parked().keys().any(|&parked| parked != lane.0)
    }
}

struct LaneWaiting {
    lanes: LanesWaiting,
    lane: Lane,
}

impl Drop for LaneWaiting {
    fn drop(&mut self) {
        let mut parked = self.lanes.parked();
        if let Some(count) = parked.get_mut(&self.lane.0) {
            *count -= 1;
            if *count == 0 {
                parked.remove(&self.lane.0);
            }
        }
        drop(parked);
        self.lanes.changed.notify_waiters();
    }
}

/// One provider slot, owned first by the handshake and then by the worker.
struct Slot {
    state: Arc<Mutex<State>>,
    changed: Arc<Notify>,
    connecting: bool,
    /// The one connect after a pause, by id; ending it in any way lets the next one go.
    probe: Option<u64>,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers the new connection's worker under `state` and hands this slot to it.
    /// [`Error::Closed`] when the runtime is shutting down and the worker cannot run.
    fn start(
        mut self,
        mut state: MutexGuard<'_, State>,
        conn: Connection,
        config: PoolConfig,
        usage: Option<Arc<Usage>>,
        host: String,
        lane: Option<Lane>,
        cached: bool,
        keep: Arc<KeepWarm>,
    ) -> Result<(mpsc::Sender<Request>, Load, u32, Arc<AtomicUsize>), Failure> {
        state.connecting -= 1;
        self.connecting = false;
        if let Some(id) = self.probe.take() {
            state.end_probe(id);
        }
        let (tx, rx) = mpsc::channel(config.pipeline_depth);
        let load = Arc::new(AtomicUsize::new(0));
        let wanted: Arc<AtomicUsize> = Arc::default();
        let acquired = Load::watched(&load, &self.changed);
        let link = Arc::clone(conn.link());
        let id = link.id;
        // A runtime that is shutting down drops the new task inside `spawn`, while `state`
        // is still locked. The task holds no slot yet, so that drop never locks; the slot
        // follows through `give` once the lock is released.
        let (give, take) = oneshot::channel::<Self>();
        let task = tokio::spawn(async move {
            if let Ok(slot) = take.await {
                run(slot, conn, rx, config, usage, host, keep).await;
            }
        });
        state.failed_at = None;
        state.connect_error = None;
        state.connected = true;
        state.workers.push(Worker {
            lane: AtomicU64::new(lane.map_or(0, |lane| lane.0)),
            cached: AtomicBool::new(cached),
            tx: tx.clone(),
            load,
            wanted: Arc::clone(&wanted),
            task: task.abort_handle(),
            link,
        });
        // A throttle set while these connects were pending must not hold below them.
        let open = state.workers.iter().filter(|w| !w.tx.is_closed()).count();
        if state.throttle.is_some() && open > state.limit(config.max_connections) {
            state.throttle = Some((open, Instant::now()));
        }
        let changed = Arc::clone(&self.changed);
        // Unlocked before the handoff: a slot the task drops takes the lock again.
        drop(state);
        let handed = give.send(self);
        changed.notify_waiters();
        handed
            .map(|()| (tx, acquired, id, wanted))
            .map_err(|_| Failure::Request(Error::Closed))
    }

    fn retire(&self, rx: &mut mpsc::Receiver<Request>, floor: usize) -> bool {
        let state = self.lock();
        if state.workers.iter().filter(|w| !w.tx.is_closed()).count() <= floor {
            return false;
        }
        // Remove it from dispatch under the same lock that protects the warm floor.
        rx.close();
        drop(state);
        true
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut state = self.lock();
        state.slots -= 1;
        if self.connecting {
            state.connecting -= 1;
        }
        if let Some(id) = self.probe {
            state.end_probe(id);
        }
        drop(state);
        self.changed.notify_waiters();
    }
}

/// Counts a [`Pool::retry`] login while it runs, and wakes retries that joined it.
struct Retrying<'a>(&'a Pool);

impl Drop for Retrying<'_> {
    fn drop(&mut self) {
        self.0.lock().retrying -= 1;
        self.0.changed.notify_waiters();
    }
}

/// Whether `worker` is a valid pipelining fallback for a `fresh` hedge once
/// `fallback_at` elapses: never the avoided socket, never a socket already suspected
/// stalled, and never the sole live socket when the caller did not identify which socket
/// it is racing.
fn fresh_fallback_candidate(
    worker: &Worker,
    workers_len: usize,
    avoid: Option<u32>,
    stall_age: Duration,
) -> bool {
    avoid != Some(worker.link.id)
        && !worker.link.is_suspected_stalled(stall_age)
        && (avoid.is_some() || workers_len > 1)
}

/// Whether a request of `lane` may use `worker`: idle, or running that lane's work.
fn in_lane(worker: &Worker, lane: Option<Lane>) -> bool {
    lane.is_none_or(|lane| {
        worker.load.load(Ordering::Relaxed) == 0 || worker.lane.load(Ordering::Relaxed) == lane.0
    })
}

/// Parameters for a `fresh` hedge request: an optional connection to avoid and the
/// instant after which pipelining onto a healthy non-avoided socket is allowed.
#[derive(Clone, Copy)]
struct Fresh {
    avoid: Option<u32>,
    fallback_at: tokio::time::Instant,
}

/// Registers a `fresh` hedge, with the connection it avoids, as waiting for an idle
/// socket; dropping removes it and wakes.
struct FreshWaiter<'a> {
    pool: &'a Pool,
    avoid: Option<u32>,
}

impl<'a> FreshWaiter<'a> {
    fn enter(pool: &'a Pool, avoid: Option<u32>) -> Self {
        pool.lock().fresh_waiters.push(avoid);
        Self { pool, avoid }
    }
}

impl Drop for FreshWaiter<'_> {
    fn drop(&mut self) {
        let mut state = self.pool.lock();
        if let Some(index) = state.fresh_waiters.iter().position(|&a| a == self.avoid) {
            state.fresh_waiters.swap_remove(index);
        }
        drop(state);
        self.pool.changed.notify_waiters();
    }
}

/// Explicit provider refusal errors that immediately clamp the pool's connection limit.
const fn is_refusal(error: &Error) -> bool {
    matches!(
        error,
        Error::ConnectionLimit { .. } | Error::AuthRejected { .. }
    )
}

/// What ended an idle wait.
/// Owns one connection: keeps up to `pipeline_depth` requests in flight and answers
/// them in order. On idle timeout above the warm floor or when the pool lets go of it,
/// it says QUIT and exits; it also exits when the provider hangs up or on a
/// connection-level error. Any requests still queued are dropped, which callers see
/// as unanswered and retry.
async fn run(
    slot: Slot,
    mut conn: Connection,
    mut rx: mpsc::Receiver<Request>,
    config: PoolConfig,
    usage: Option<Arc<Usage>>,
    host: String,
    keep: Arc<KeepWarm>,
) {
    let mut in_flight = VecDeque::with_capacity(config.pipeline_depth);
    // Keep-warm STATs on the wire ahead of everything in `in_flight`.
    let mut owed = 0;
    loop {
        if in_flight.is_empty() {
            conn.link().set(Phase::Idle);
            let link = Arc::clone(conn.link());
            let mut warm = None;
            let mut keep_at = keep
                .eligible(&link)
                .then(|| tokio::time::Instant::now() + KEEP_WARM_EVERY);
            let mut idle_until = tokio::time::Instant::now() + config.idle_timeout;
            loop {
                let woke = tokio::select! {
                    biased;
                    request = rx.recv() => Idle::Request(request),
                    // Bytes with no keep-warm reply owed are the provider hanging up.
                    ready = async {
                        if owed > 0 {
                            Some(conn.reply_ready().await)
                        } else {
                            conn.hung_up().await;
                            None
                        }
                    } => ready.map_or(Idle::HungUp, Idle::Reply),
                    () = tokio::time::sleep_until(keep_at.unwrap_or(idle_until)),
                        if owed == 0 && keep_at.is_some() => Idle::Keep,
                    () = tokio::time::sleep_until(idle_until), if owed == 0 => Idle::Expired,
                };
                match woke {
                    Idle::Request(Some(request)) => {
                        enqueue(&mut conn, &mut in_flight, request);
                        // Dropped unsent: nothing to read, so keep idling.
                        if in_flight.is_empty() {
                            continue;
                        }
                        break;
                    }
                    // Retired or dropped: the account permit stays held until the provider
                    // has let the connection go.
                    Idle::Request(None) => {
                        while owed > 0 {
                            if conn.read_keep_warm().await.is_err() {
                                return;
                            }
                            owed -= 1;
                        }
                        return conn.quit().await;
                    }
                    Idle::HungUp => {
                        drop(rx);
                        slot.changed.notify_waiters();
                        let reason = conn.hang_up_reason().await;
                        tracing::debug!(
                            host = host.as_str(),
                            %reason,
                            "provider closed an idle connection"
                        );
                        return;
                    }
                    Idle::Reply(ready) => {
                        if let Err(error) = match ready {
                            Ok(()) => conn.read_keep_warm().await,
                            Err(error) => Err(error),
                        } {
                            dropped(&host, &error, rx.len());
                            return;
                        }
                        owed -= 1;
                    }
                    Idle::Keep => {
                        if warm.is_none() {
                            warm = keep.join(&link);
                        }
                        let id = keep.id().filter(|_| {
                            keep.active() && !usage.as_ref().is_some_and(|u| u.exhausted())
                        });
                        let (Some(_), Some(id)) = (&warm, id) else {
                            warm = None;
                            keep_at = keep
                                .eligible(&link)
                                .then(|| tokio::time::Instant::now() + KEEP_WARM_EVERY);
                            continue;
                        };
                        let sent = conn.send_keep_warm(&id);
                        if let Err(error) = match sent {
                            Ok(()) => conn.flush().await,
                            Err(error) => Err(error),
                        } {
                            dropped(&host, &error, rx.len());
                            return;
                        }
                        keep.sent();
                        owed += 1;
                        keep_at = Some(tokio::time::Instant::now() + KEEP_WARM_EVERY);
                    }
                    Idle::Expired if warm.is_some() => {
                        idle_until = tokio::time::Instant::now() + config.idle_timeout;
                    }
                    Idle::Expired => {
                        let floor = if usage.as_ref().is_some_and(|u| u.exhausted()) {
                            0
                        } else {
                            config.min_connections
                        };
                        if slot.retire(&mut rx, floor) {
                            // Closed before QUIT, so no request is sent to this connection.
                            drop(rx);
                            return conn.quit().await;
                        }
                        // A warm connection waits on, silent like a downloader's.
                        idle_until = tokio::time::Instant::now() + config.idle_timeout;
                    }
                }
            }
        }
        while in_flight.len() < config.pipeline_depth {
            match rx.try_recv() {
                Ok(request) => enqueue(&mut conn, &mut in_flight, request),
                Err(_) => break,
            }
        }
        if let Err(error) = conn.flush().await {
            let head = in_flight.pop_front();
            dropped(&host, &error, in_flight.len() + rx.len());
            if let Some(request) = head {
                request.answer(Err(error), Duration::ZERO, false, false);
            }
            return;
        }
        let written = Instant::now();
        for request in &mut in_flight {
            if let Some(trace) = &mut request.trace {
                trace.written(written);
            }
        }
        while owed > 0 {
            if let Err(error) = conn.read_keep_warm().await {
                dropped(&host, &error, in_flight.len() + rx.len());
                return;
            }
            owed -= 1;
        }
        let Some(mut request) = in_flight.pop_front() else {
            continue;
        };
        conn.link().start_body(
            request
                .tag
                .probe
                .as_ref()
                .map(|probe| u64::from(probe.size))
                .or(request.tag.expected.decoded_len)
                .unwrap_or(0),
        );
        let head = Instant::now();
        let mut first_byte = None;
        let mut read_end = None;
        let provider = request.tag.provider;
        request.tag.step(Step::Reading { provider });
        let abandoned = request
            .reply
            .as_ref()
            .is_none_or(oneshot::Sender::is_closed);
        let link = Arc::clone(conn.link());
        link.set(if abandoned {
            Phase::Draining
        } else {
            Phase::Reply
        });
        let outbox = conn.outbox();
        let mut sent_late = Vec::new();
        let wait = request.tag.probe.as_ref().and_then(|p| p.wait.clone());
        conn.serve(wait, abandoned);
        let mut replied = false;
        let result = {
            let (command, tag) = (&request.command, &request.tag);
            let read = async {
                match command {
                    Command::Body => {
                        let read = conn
                            .read_body_with(tag.progress.as_ref(), tag.expect, tag.expected, || {
                                replied = true;
                                first_byte = Some(Instant::now());
                                tag.step(Step::Receiving { provider });
                            })
                            .await;
                        read_end = Some(Instant::now());
                        read.and_then(|body| {
                            tag.expected.validate(&body)?;
                            Ok(Some(body))
                        })
                    }
                    Command::Stat => conn.read_stat().await.map(|()| None),
                }
            };
            let mut read = pin!(read);
            // A caller that leaves mid-read shortens the wait for a silent provider.
            let mut caller = request.reply.as_mut().filter(|_| !abandoned);
            // The next request goes out during this read, so its first byte does not wait
            // for this body plus a round trip. Only one: a sent command cannot be recalled,
            // and one still queued is dropped unsent if its reader seeks away.
            poll_fn(|cx| {
                while in_flight.is_empty() && config.pipeline_depth > 1 {
                    let Poll::Ready(Some(next)) = rx.poll_recv(cx) else {
                        break;
                    };
                    if let Some(next) = send_late(&outbox, next) {
                        sent_late.push(next.message_id.clone());
                        in_flight.push_back(next);
                    }
                }
                if let Poll::Ready(result) = read.as_mut().poll(cx) {
                    return Poll::Ready(result);
                }
                if caller
                    .as_mut()
                    .is_some_and(|reply| reply.poll_closed(cx).is_ready())
                {
                    caller = None;
                    link.leave();
                }
                Poll::Pending
            })
            .await
        };
        conn.adopt_sent(sent_late);
        let drain_cut = conn.served();
        let timing = match request.command {
            Command::Body => conn.timing(),
            Command::Stat => Timing::default(),
        };
        let reusable = result
            .as_ref()
            .map_or_else(Error::is_connection_reusable, |_| true);
        if let Err(error) = &result
            && !reusable
        {
            dropped(&host, error, in_flight.len() + rx.len());
        }
        if let (Some(trace), Some(first_byte), Some(read_end)) =
            (&mut request.trace, first_byte, read_end)
        {
            trace.replied(ReplyTimes {
                head,
                first_byte,
                read_end,
                end: Instant::now(),
                decode: timing.decode,
            });
        }
        // A dropped receiver means the caller was cancelled; the reply is drained anyway.
        request.answer(result, timing.decode, replied, drain_cut);
        if !reusable {
            return;
        }
    }
}

/// Expected now and then (provider resets, stalls); the requests are re-dispatched.
fn dropped(host: &str, error: &Error, requeued: usize) {
    tracing::debug!(host, reason = %error, requeued, "provider connection dropped");
}

/// What woke an idle connection.
enum Idle {
    /// The request channel yielded; `None` means the pool let go of the connection.
    Request(Option<Request>),
    /// A keep-warm STAT's reply is ready to read.
    Reply(Result<(), Error>),
    HungUp,
    Keep,
    Expired,
}

/// Queues `request`'s command on the outbox; `None` if it needs no reply after all.
fn send_late(outbox: &Mutex<Vec<u8>>, mut request: Request) -> Option<Request> {
    if request
        .reply
        .as_ref()
        .is_none_or(oneshot::Sender::is_closed)
    {
        return None;
    }
    if let Err(error) = validate_message_id(&request.message_id) {
        request.answer(Err(error), Duration::ZERO, false, false);
        return None;
    }
    let verb: &[u8] = match request.command {
        Command::Body => b"BODY <",
        Command::Stat => b"STAT <",
    };
    let mut commands = outbox.lock().unwrap_or_else(PoisonError::into_inner);
    commands.extend_from_slice(verb);
    commands.extend_from_slice(request.message_id.as_bytes());
    commands.extend_from_slice(b">\r\n");
    drop(commands);
    if let Some(trace) = &mut request.trace {
        trace.written(Instant::now());
    }
    Some(request)
}

fn enqueue(conn: &mut Connection, in_flight: &mut VecDeque<Request>, request: Request) {
    // The caller left while it was queued: sending it would only delay the requests
    // behind it. Dropping records it cancelled.
    if request
        .reply
        .as_ref()
        .is_none_or(oneshot::Sender::is_closed)
    {
        return;
    }
    let sent = match request.command {
        Command::Body => conn.send_body(&request.message_id),
        Command::Stat => conn.send_stat(&request.message_id),
    };
    match sent {
        Ok(()) => in_flight.push_back(request),
        Err(error) => request.answer(Err(error), Duration::ZERO, false, false),
    }
}

#[cfg(test)]
#[path = "pool_contention_tests.rs"]
mod contention_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    #[tokio::test]
    async fn playback_load_counts_admission_waits_and_releases_cancelled_waiters() {
        let endpoint = Endpoint::new(
            "127.0.0.1",
            1,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let downloads = Downloads::new(1);
        let held = downloads.acquire(true, 1).await.unwrap();
        let pool = Pool::new(
            endpoint,
            PoolConfig {
                max_connections: 4,
                pipeline_depth: 2,
                idle_timeout: Duration::from_secs(60),
                min_connections: 0,
            },
            Arc::clone(&downloads),
        )
        .unwrap();
        let mut request = Box::pin(pool.body("poc@loopback.invalid"));
        assert!(
            std::future::poll_fn(|cx| Poll::Ready(request.as_mut().poll(cx)))
                .await
                .is_pending()
        );
        assert_eq!(pool.busy(), 0);
        assert_eq!(pool.busy_permille(false), 125);
        // Playback ranks this pool against its current capacity, rather than the
        // configured ceiling the server has just refused.
        pool.lock().throttle = Some((2, Instant::now()));
        assert_eq!(pool.busy_permille(false), 250);
        drop(request);
        assert_eq!(pool.busy_permille(false), 0);
        assert_eq!(pool.lock().connecting, 0);
        assert_eq!(downloads.available_permits(), 0);
        drop(held);
        assert_eq!(downloads.available_permits(), 1);
    }

    #[tokio::test]
    async fn expired_admission_reuses_an_idle_connection_but_never_opens_one() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 2,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(4)).unwrap();
        let deadline = Some(tokio::time::Instant::now());
        assert!(matches!(
            pool.select(
                Workload::Stream,
                None,
                deadline,
                None,
                &mut Flight::default()
            )
            .await,
            Err(Failure::Request(Error::Unavailable))
        ));
        assert_eq!(server.peak_connections(), 0);
        assert_eq!(pool.lock().connecting, 0);

        let Ok(Some((_, load, _, connection, _))) = pool
            .select(Workload::Stream, None, None, None, &mut Flight::default())
            .await
        else {
            panic!("a connection opens before admission expires");
        };
        drop(load);
        let Ok(Some((_, load, _, reused, _))) = pool
            .select(
                Workload::Stream,
                None,
                deadline,
                None,
                &mut Flight::default(),
            )
            .await
        else {
            panic!("an idle connection is reusable after admission expires");
        };
        assert_eq!(reused, connection);
        assert_eq!(server.peak_connections(), 1);
        drop(load);
        pool.abort();
    }

    fn login_pool(port: u16, max_connections: usize) -> Pool {
        let credentials = crate::vendor::nntp::Credentials {
            username: "user".into(),
            password: "secret".into(),
        };
        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            Some(credentials),
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections,
            pipeline_depth: 1,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        Pool::new(endpoint, config, Downloads::new(max_connections)).unwrap()
    }

    #[test]
    fn a_refused_burst_counts_once_and_each_failed_probe_doubles_the_pause() {
        let start = Instant::now();
        let mut state = State::default();
        let at = |secs| start + Duration::from_secs(secs);
        assert_eq!(
            state.pause(PauseKind::Login, "no", start, at(1)),
            (true, LOGIN_PAUSE)
        );
        // Connects started with the first are refused in the same burst.
        let (new_run, _) = state.pause(PauseKind::Login, "no", start, at(2));
        assert!(!new_run);
        assert_eq!(state.pause.as_ref().map(|p| p.delay), Some(LOGIN_PAUSE));
        assert!(!state.may_dial(at(30)));
        assert_eq!(state.take_dials(4, at(30)), (0, None));

        // One probe once the pause ends; the rest wait for it.
        assert_eq!(state.take_dials(4, at(61)), (1, Some(1)));
        assert_eq!(state.take_dials(4, at(61)), (0, None));
        let mut probe = at(61);
        for expected in [120, 240, 480, 600, 600] {
            state.end_probe(state.probes);
            let (new_run, wait) = state.pause(PauseKind::Login, "no", probe, probe);
            assert!(!new_run);
            assert_eq!(wait, Duration::from_secs(expected));
            probe += wait;
        }
        // A different refusal starts its own ladder and warning.
        assert_eq!(
            state.pause(PauseKind::Limit, "full", probe, probe),
            (true, LIMIT_PAUSE)
        );
    }

    #[test]
    fn a_finished_probe_never_releases_a_newer_one() {
        let now = Instant::now();
        let mut state = State::default();
        state.pause(PauseKind::Login, "no", now, now);
        state.pause.as_mut().unwrap().until = now;
        let (_, old) = state.take_dials(1, now);
        // The old probe is refused: a new pause, and a retry takes the next probe
        // before the old slot is dropped.
        state.pause(PauseKind::Login, "no", now, now);
        state.pause.as_mut().unwrap().until = now;
        let (_, new) = state.take_dials(1, now);
        assert_ne!(old, new);
        state.end_probe(old.unwrap());
        assert!(!state.may_dial(now), "the newer probe still runs");
        assert_eq!(state.take_dials(1, now), (0, None));
        state.end_probe(new.unwrap());
        assert!(state.may_dial(now));
    }

    /// Accepts two connects: the first logs in after `slow`, the second is refused at once.
    async fn one_slow_login_one_refused(slow: Duration) -> u16 {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for accepted in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    write.write_all(b"200 ready\r\n").await.unwrap();
                    let mut lines = tokio::io::BufReader::new(read).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let reply: &[u8] = if !line.contains("PASS") {
                            b"381 more\r\n"
                        } else if accepted == 0 {
                            tokio::time::sleep(slow).await;
                            b"281 ok\r\n"
                        } else {
                            b"481 Authentication failed\r\n"
                        };
                        if write.write_all(reply).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn a_login_finishing_after_a_refusal_ends_the_pause() {
        let port = one_slow_login_one_refused(Duration::from_millis(300)).await;
        let pool = login_pool(port, 2);
        pool.prewarm(2).await;
        let state = pool.lock();
        assert!(state.pause.is_none(), "a working login outranks a refusal");
        assert_eq!(state.live(), 1);
        drop(state);
        assert!(!pool.blocked());
        pool.abort();
    }

    #[tokio::test]
    async fn a_refused_login_with_a_live_connection_throttles_and_paces() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let pool = login_pool(server.addr().port(), 4);
        pool.prewarm(1).await;
        assert_eq!(server.logins(), 1);
        server.refuse_logins(Some("481 Authentication failed"));
        pool.prewarm(2).await;
        assert_eq!(server.logins(), 2);
        {
            let state = pool.lock();
            assert!(
                state.pause.is_none(),
                "the live connection proves the login"
            );
            assert!(state.throttle.is_some() && state.backoff.is_some());
            assert_eq!(state.live(), 1);
        }
        // Held by the backoff: no login until it ends.
        pool.prewarm(4).await;
        assert_eq!(server.logins(), 2);
        assert!(!pool.blocked());
        pool.abort();
    }

    #[tokio::test]
    async fn a_cancelled_probe_lets_the_next_one_go() {
        let server = crate::vendor::testkit::LoopbackServer::start_impaired(
            Vec::new(),
            crate::vendor::testkit::Impairment {
                handshake_delay: Duration::from_millis(500),
                ..crate::vendor::testkit::Impairment::default()
            },
        )
        .await
        .unwrap();
        let pool = login_pool(server.addr().port(), 2);
        let now = Instant::now();
        pool.lock().pause(PauseKind::Login, "refused", now, now);
        pool.lapse_pause();
        let cancelled = timeout(Duration::from_millis(50), pool.retry()).await;
        assert!(cancelled.is_err());
        assert!(
            pool.lock()
                .pause
                .as_ref()
                .is_some_and(|p| p.probing.is_none())
        );
        assert!(!pool.blocked(), "the next connect may still probe");
        assert_eq!(pool.retry().await, Ok(()));
        assert!(pool.paused().is_none());
        pool.abort();
    }

    #[tokio::test]
    async fn a_probe_that_cannot_reach_the_server_ends_the_pause() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let pool = login_pool(port, 2);
        let now = Instant::now();
        pool.lock().pause(PauseKind::Login, "refused", now, now);
        let reason = pool.retry().await.expect_err("unreachable");
        assert!(reason.contains("Could not reach"), "{reason}");
        assert!(pool.paused().is_none(), "not another refused login");
        assert_eq!(pool.connect_error().as_deref(), Some(&*reason));
    }

    #[tokio::test]
    async fn concurrent_retries_share_one_login() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let pool = login_pool(server.addr().port(), 2);
        let (first, second) = tokio::join!(pool.retry(), pool.retry());
        assert_eq!((first, second), (Ok(()), Ok(())));
        assert_eq!(server.logins(), 1);
        pool.abort();
    }

    /// A STAT pool on `listener`'s port: one connection, four requests deep.
    fn stat_pool(listener: &tokio::net::TcpListener) -> Arc<Pool> {
        let endpoint = Endpoint::new(
            "127.0.0.1",
            listener.local_addr().unwrap().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 1,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        Arc::new(Pool::new(endpoint, config, Downloads::new(8)).unwrap())
    }

    /// A tag whose steps land in `trace` under `segment` and whose permit is counted.
    fn traced(trace: &Arc<crate::vendor::core::trace::Trace>, segment: u32) -> Tag {
        Tag {
            workload: Workload::Health,
            probe: Some(Probe {
                trace: Some(Arc::clone(trace)),
                wait: None,
                watch: None,
                segment,
                hedge: false,
                size: 0,
                held: Some(Arc::new(AtomicUsize::new(0))),
                reader: 0,
            }),
            ..Tag::UNTRACKED
        }
    }

    /// Each attempt of `segment`: its permit grant and how it ended, exactly once each.
    fn attempts(trace: &crate::vendor::core::trace::Trace, segment: u32) -> (usize, Vec<Outcome>) {
        let (records, dropped) = trace.records();
        assert_eq!(dropped, 0);
        let (mut permitted, mut done) = (0, Vec::new());
        for record in records {
            match record.event {
                crate::vendor::core::trace::Event::Segment {
                    segment: s,
                    step: Step::Permitted { .. },
                    ..
                } if s == segment => permitted += 1,
                crate::vendor::core::trace::Event::Segment {
                    segment: s,
                    step: Step::Done { outcome, .. },
                    ..
                } if s == segment => done.push(outcome),
                _ => {}
            }
        }
        (permitted, done)
    }

    /// Every permit is back and no request still counts one as held.
    async fn released(pool: &Pool, tags: &[&Tag]) {
        tokio::time::timeout(Duration::from_secs(3), async {
            while pool.free_permits() != pool.total_permits() || pool.busy() != 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("every permit is released");
        for tag in tags {
            let held = tag.probe.as_ref().and_then(|p| p.held.as_ref()).unwrap();
            assert_eq!(held.load(Ordering::Relaxed), 0);
        }
    }

    /// Greets, then answers each STAT with `223 0 <answer(id)>` until the socket closes.
    async fn answer_stats(
        stream: tokio::net::TcpStream,
        answer: impl Fn(&str) -> String,
    ) -> Vec<String> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let (read, mut write) = stream.into_split();
        write.write_all(b"200 ready\r\n").await.unwrap();
        let mut lines = tokio::io::BufReader::new(read).lines();
        let mut seen = Vec::new();
        while let Ok(Some(line)) = lines.next_line().await {
            let id = line
                .strip_prefix("STAT <")
                .and_then(|l| l.strip_suffix('>'));
            let id = id.expect("only STAT is sent").to_owned();
            let reply = format!("223 0 <{}>\r\n", answer(&id));
            if write.write_all(reply.as_bytes()).await.is_err() {
                break;
            }
            seen.push(id);
        }
        seen
    }

    #[tokio::test]
    async fn a_swapped_reply_retires_the_socket_and_each_request_completes_once() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pool = stat_pool(&listener);
        let server = {
            let pool = Arc::clone(&pool);
            tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let (read, mut write) = stream.into_split();
                write.write_all(b"200 ready\r\n").await.unwrap();
                let mut lines = tokio::io::BufReader::new(read).lines();
                assert_eq!(lines.next_line().await.unwrap().unwrap(), "STAT <h@test>");
                // `h` holds the connection until `x` and `y` are queued behind it, so the
                // worker sends both before it reads a reply to either.
                while pool.busy() < 3 {
                    tokio::task::yield_now().await;
                }
                write.write_all(b"223 0 <h@test>\r\n").await.unwrap();
                assert_eq!(lines.next_line().await.unwrap().unwrap(), "STAT <x@test>");
                assert_eq!(lines.next_line().await.unwrap().unwrap(), "STAT <y@test>");
                // `y`'s reply first: `x` must not take it as its own.
                write.write_all(b"223 0 <y@test>\r\n").await.unwrap();
                // The client drops this socket rather than read on.
                assert!(lines.next_line().await.unwrap().is_none());
                let (fresh, _) = listener.accept().await.unwrap();
                let mut seen = answer_stats(fresh, str::to_owned).await;
                seen.sort();
                assert_eq!(seen, ["x@test", "y@test"]);
                assert!(
                    tokio::time::timeout(Duration::from_millis(50), listener.accept())
                        .await
                        .is_err()
                );
            })
        };
        pool.prewarm(1).await;

        let trace = Arc::new(crate::vendor::core::trace::Trace::new(1024));
        let (h, x, y) = (traced(&trace, 0), traced(&trace, 1), traced(&trace, 2));
        let (rh, rx, ry) = tokio::join!(
            pool.fetch(Command::Stat, "h@test", &h),
            pool.fetch(Command::Stat, "x@test", &x),
            pool.fetch(Command::Stat, "y@test", &y),
        );
        assert!(matches!((rh, rx, ry), (Ok(None), Ok(None), Ok(None))));
        released(&pool, &[&h, &x, &y]).await;
        pool.abort();
        server.await.unwrap();

        assert_eq!(attempts(&trace, 0), (1, vec![Outcome::Retrieved]));
        // `x` got the wrong article; `y`, queued behind it, was lost with the socket.
        let wrong = Outcome::NotRetrieved(Reason::Protocol);
        assert_eq!(attempts(&trace, 1), (2, vec![wrong, Outcome::Retrieved]));
        let lost = Outcome::NotRetrieved(Reason::Network);
        assert_eq!(attempts(&trace, 2), (2, vec![lost, Outcome::Retrieved]));
    }

    #[tokio::test]
    async fn a_provider_that_keeps_answering_another_article_stops_at_the_retry_limit() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pool = stat_pool(&listener);
        let accepts = Arc::new(AtomicUsize::new(0));
        let server = {
            let accepts = Arc::clone(&accepts);
            tokio::spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    accepts.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(answer_stats(stream, |_| "other@test".to_owned()));
                }
            })
        };

        let trace = Arc::new(crate::vendor::core::trace::Trace::new(1024));
        let tag = traced(&trace, 0);
        // Bounded, so retries that never stop fail the test instead of hanging it.
        let result = timeout(
            Duration::from_secs(5),
            pool.fetch(Command::Stat, "x@test", &tag),
        )
        .await
        .expect("retries stop at the limit");
        assert!(matches!(result, Err(Failure::Request(Error::WrongArticle))));
        released(&pool, &[&tag]).await;
        pool.abort();
        server.abort();

        assert_eq!(accepts.load(Ordering::SeqCst), MAX_RETRIES + 1);
        let wrong = Outcome::NotRetrieved(Reason::Protocol);
        assert_eq!(
            attempts(&trace, 0),
            (MAX_RETRIES + 1, vec![wrong; MAX_RETRIES + 1])
        );
    }

    struct ReleaseWatch {
        ports: (u16, u16),
        open_at_release: OnceLock<bool>,
    }

    impl std::task::Wake for ReleaseWatch {
        fn wake(self: Arc<Self>) {
            let _ = self.open_at_release.set(established(self.ports));
        }
    }

    fn established((local, remote): (u16, u16)) -> bool {
        let table = std::fs::read_to_string("/proc/self/net/tcp").unwrap();
        table.lines().skip(1).any(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            fields[1].ends_with(&format!(":{local:04X}"))
                && fields[2].ends_with(&format!(":{remote:04X}"))
                && fields[3] == "01"
        })
    }

    struct Scripted {
        pool: Pool,
        account: Arc<Semaphore>,
        server: tokio::io::BufReader<tokio::net::TcpStream>,
        ports: (u16, u16),
    }

    async fn scripted(idle_timeout: Duration) -> Scripted {
        use tokio::io::AsyncWriteExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 1,
            pipeline_depth: 1,
            idle_timeout,
            min_connections: 0,
        };
        let account = Arc::new(Semaphore::new(1));
        let pool = Pool::new(endpoint, config, Downloads::new(4))
            .unwrap()
            .with_account(Arc::clone(&account));
        let accept = async {
            let (mut stream, peer) = listener.accept().await.unwrap();
            stream.write_all(b"200 ready\r\n").await.unwrap();
            (stream, peer.port())
        };
        let mut flight = Flight::default();
        let ((stream, client), opened) = tokio::join!(
            accept,
            pool.select(Workload::Stream, None, None, None, &mut flight)
        );
        let Ok(Some((_, load, _, _, _))) = opened else {
            panic!("the connection opens");
        };
        drop(load);
        Scripted {
            pool,
            account,
            server: tokio::io::BufReader::new(stream),
            ports: (client, port),
        }
    }

    #[tokio::test]
    async fn an_account_permit_outlives_a_socket_closed_without_quit() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        for broken in [false, true] {
            let Scripted {
                pool,
                account,
                mut server,
                ports,
            } = scripted(Duration::from_secs(60)).await;
            let watch = Arc::new(ReleaseWatch {
                ports,
                open_at_release: OnceLock::new(),
            });
            let waker = std::task::Waker::from(Arc::clone(&watch));
            let mut waiter = Box::pin(Arc::clone(&account).acquire_owned());
            assert!(
                waiter
                    .as_mut()
                    .poll(&mut std::task::Context::from_waker(&waker))
                    .is_pending()
            );
            let request = broken.then(|| {
                let pool = pool.clone();
                tokio::spawn(async move { pool.body("gone@test").await.map(|_| ()) })
            });
            if broken {
                let mut line = String::new();
                server.read_line(&mut line).await.unwrap();
                server.get_mut().write_all(b"400 bye\r\n").await.unwrap();
            } else {
                pool.abort();
            }
            timeout(Duration::from_secs(5), async {
                while watch.open_at_release.get().is_none() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("the permit comes back");
            assert_eq!(
                watch.open_at_release.get(),
                Some(&false),
                "broken={broken}: the permit was released while the socket was open"
            );
            drop(waiter);
            if let Some(request) = request {
                request.abort();
            }
            pool.abort();
        }
    }

    #[tokio::test]
    async fn an_account_permit_is_held_until_the_provider_closes_a_retired_or_idle_connection() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        for (idle_timeout, retire) in [
            (Duration::from_secs(60), true),
            (Duration::from_millis(20), false),
        ] {
            let mut scripted = scripted(idle_timeout).await;
            if retire {
                scripted.pool.retire();
            }
            let mut line = String::new();
            timeout(Duration::from_secs(5), scripted.server.read_line(&mut line))
                .await
                .expect("the connection says goodbye")
                .unwrap();
            assert_eq!(line.trim(), "QUIT", "retire={retire}");
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert_eq!(scripted.account.available_permits(), 0, "retire={retire}");
            scripted
                .server
                .get_mut()
                .write_all(b"205 bye\r\n")
                .await
                .unwrap();
            drop(scripted.server);
            timeout(Duration::from_secs(5), async {
                while scripted.account.available_permits() == 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the permit comes back once the provider closed");
        }
    }

    async fn loopback_pool(
        max_connections: usize,
    ) -> (Pool, crate::vendor::testkit::LoopbackServer) {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(16)).unwrap();
        (pool, server)
    }

    async fn pending<F: Future + Unpin>(future: &mut F) {
        assert!(
            poll_fn(|cx| Poll::Ready(Pin::new(&mut *future).poll(cx)))
                .await
                .is_pending()
        );
    }

    #[tokio::test]
    async fn work_below_playback_and_cache_resumes_once_both_leave() {
        let (pool, _server) = loopback_pool(4).await;
        let stream = Present::start(&pool, false);
        let cache = Present::start(&pool, true);
        let mut flight = Flight::default();
        let mut queued = Box::pin(pool.select(Workload::Queue, None, None, None, &mut flight));
        pending(&mut queued).await;
        drop(stream);
        drop(cache);
        let resumed = timeout(STREAM_LINGER * 3, queued).await;
        assert!(
            matches!(resumed, Ok(Ok(_))),
            "background work stayed parked"
        );
        pool.abort();
    }

    #[tokio::test]
    async fn background_work_resumes_when_a_parked_playback_request_gives_up() {
        let (pool, _server) = loopback_pool(2).await;
        let mut held = Vec::new();
        for _ in 0..2 {
            let Ok(Some((_, load, _, _, _))) = pool
                .select(Workload::Queue, None, None, None, &mut Flight::default())
                .await
            else {
                panic!("a connection opens");
            };
            held.push(load);
        }
        let mut playback = Box::pin(pool.body("parked@loopback.invalid"));
        pending(&mut playback).await;
        assert_eq!(pool.stream_parked.load(Ordering::Relaxed), 1);
        let mut queued = Box::pin(below_viewers(&pool));
        pending(&mut queued).await;
        drop(playback);
        let resumed = timeout(Duration::from_secs(1), queued).await;
        assert!(
            matches!(resumed, Ok(Ok(_))),
            "background work stayed parked"
        );
        drop(held);
        pool.abort();
    }

    async fn below_viewers(pool: &Pool) -> Result<Option<Picked>, Failure> {
        loop {
            pool.downloads.viewers().clear().await;
            match pool
                .select(Workload::Queue, None, None, None, &mut Flight::default())
                .await
            {
                Ok(None) => {}
                picked => return picked,
            }
        }
    }

    async fn saturate(pool: &Pool, workload: Workload, lane: Option<Lane>, n: usize) -> Vec<Load> {
        let mut loads = Vec::new();
        for _ in 0..n {
            let Ok(Some((_, load, _, _, _))) = pool
                .select(workload, None, None, lane, &mut Flight::default())
                .await
            else {
                panic!("a connection is available");
            };
            loads.push(load);
        }
        loads
    }

    #[tokio::test]
    async fn from_sixteen_connections_work_below_cache_leaves_a_second_idle_slot() {
        for (limit, workload, opened) in [
            (15, Workload::Queue, 14),
            (16, Workload::Queue, 14),
            (16, Workload::Cache, 12),
            (24, Workload::Queue, 22),
        ] {
            let (pool, _server) = loopback_pool(limit).await;
            let requests = if workload == Workload::Cache {
                opened
            } else {
                limit + 2
            };
            let held = saturate(&pool, workload, None, requests).await;
            assert_eq!(pool.lock().workers.len(), opened, "{limit} {workload:?}");
            if workload == Workload::Queue && limit >= CACHE_HEADROOM_MIN_CONNECTIONS {
                let lane = Some(Lane::reader(1));
                let Ok(Some((_, cache, ahead, _, _))) = pool
                    .select(Workload::Cache, None, None, lane, &mut Flight::default())
                    .await
                else {
                    panic!("the cache reader gets the slot left for it");
                };
                assert_eq!(ahead, 0, "its first read waits behind nothing");
                drop(cache);
            }
            drop(held);
            pool.abort();
        }
    }

    #[tokio::test]
    async fn on_a_large_pool_work_below_viewers_keeps_two_bodies_on_a_connection() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 16,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(64)).unwrap();
        let held = saturate(&pool, Workload::Queue, None, 14 * 2).await;
        let mut flight = Flight::default();
        let mut next = Box::pin(pool.select(Workload::Queue, None, None, None, &mut flight));
        pending(&mut next).await;
        drop(next);
        drop(held);
        pool.abort();
    }

    #[tokio::test]
    async fn on_a_large_pool_a_second_job_gets_a_connection_past_the_first_jobs_backlog() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 16,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(64)).unwrap();
        let (first, second) = (Some(Lane::reader(1)), Some(Lane::reader(2)));
        let mut held: Vec<Option<Load>> = saturate(&pool, Workload::Queue, first, 28)
            .await
            .into_iter()
            .map(Some)
            .collect();
        let (mut first_flight, mut second_flight) = (Flight::default(), Flight::default());
        let mut backlog =
            Box::pin(pool.select(Workload::Queue, None, None, first, &mut first_flight));
        pending(&mut backlog).await;
        let mut job =
            Box::pin(pool.select(Workload::Queue, None, None, second, &mut second_flight));
        pending(&mut job).await;
        held[14] = None;
        pending(&mut backlog).await;
        held[0] = None;
        let taken = timeout(Duration::from_secs(1), &mut job).await;
        assert!(
            matches!(taken, Ok(Ok(Some(_)))),
            "the second job got no connection"
        );
        drop((backlog, job, held));
        pool.abort();
    }

    #[tokio::test]
    async fn a_job_that_got_its_connection_no_longer_holds_back_the_others() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 16,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(64)).unwrap();
        let (first, second) = (Some(Lane::reader(1)), Some(Lane::reader(2)));
        let mut held: Vec<Option<Load>> = saturate(&pool, Workload::Queue, first, 28)
            .await
            .into_iter()
            .map(Some)
            .collect();
        let (mut a_flight, mut b_flight) = (Flight::default(), Flight::default());
        let mut a = Box::pin(pool.select(Workload::Queue, None, None, second, &mut a_flight));
        pending(&mut a).await;
        let mut b = Box::pin(pool.select(Workload::Queue, None, None, second, &mut b_flight));
        pending(&mut b).await;
        held[14] = None;
        held[0] = None;
        let Ok(Ok(Some((_, second_holds, _, _, _)))) =
            timeout(Duration::from_secs(1), &mut a).await
        else {
            panic!("the second job got no connection");
        };
        // The first job drains to one connection: the rest sit idle.
        for load in held.iter_mut().skip(2) {
            *load = None;
        }
        let taken = timeout(Duration::from_secs(1), &mut b).await;
        assert!(
            matches!(taken, Ok(Ok(Some(_)))),
            "the second job's next request waits beside idle connections"
        );
        let mut more = Flight::default();
        let taken = timeout(
            Duration::from_secs(1),
            pool.select(Workload::Queue, None, None, first, &mut more),
        )
        .await;
        assert!(
            matches!(taken, Ok(Ok(Some(_)))),
            "the first job waits beside idle connections"
        );
        drop((a, b, held, second_holds));
        pool.abort();
    }

    #[tokio::test]
    async fn work_below_cache_yields_while_a_cache_request_waits() {
        let (pool, _server) = loopback_pool(16).await;
        let lane = Lane::reader(1);
        // Two download connections sit under the share a cache reader leaves them, with
        // pipeline room, so only the waiting cache request holds them back.
        let queue = saturate(&pool, Workload::Queue, None, 2).await;
        let cache = saturate(&pool, Workload::Cache, Some(lane), 10).await;
        let tag = Tag {
            workload: Workload::Cache,
            lane: Some(lane),
            ..Tag::UNTRACKED
        };
        let mut waiting = Box::pin(pool.fetch(Command::Body, "waiting@loopback.invalid", &tag));
        pending(&mut waiting).await;
        assert_eq!(pool.cache_parked.load(Ordering::Relaxed), 1);
        let mut below = Box::pin(below_viewers(&pool));
        pending(&mut below).await;
        drop(waiting);
        drop(cache);
        let resumed = timeout(STREAM_LINGER * 3, below).await;
        assert!(matches!(resumed, Ok(Ok(_))), "work below cache resumes");
        drop(queue);
        pool.abort();
    }

    #[test]
    fn slow_failing_retries_keep_doubling_the_backoff() {
        let start = Instant::now();
        let mut state = State::default();
        assert!(state.back_off(start, start, false));
        // Each retry starts as the hold ends and takes 6 s to fail.
        let mut retry = start + CONNECT_BACKOFF;
        for _ in 0..6 {
            assert!(!state.back_off(retry, retry + Duration::from_secs(6), false));
            retry = state.backoff.map_or(retry, |b| b.until);
        }
        let backoff = state.backoff.map(|b| (b.delay, b.failures));
        assert_eq!(backoff, Some((MAX_CONNECT_BACKOFF, 7)));
    }

    #[tokio::test]
    async fn transient_eof_after_accept_does_not_throttle_pool_limit() {
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            // Connection 1 stays open and healthy.
            let (mut first, _) = listener.accept().await.unwrap();
            first.write_all(b"200 ready\r\n").await.unwrap();
            first.flush().await.unwrap();
            // Connection 2 accepts TCP then closes immediately (EOF at Stage::Greeting).
            let (second, _) = listener.accept().await.unwrap();
            drop(second);
            // Keep connection 1 alive until the test ends.
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop(first);
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 4,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(8)).unwrap();
        pool.prewarm(1).await;
        assert_eq!(pool.live(), 1);

        // Second connect hits transient EOF after accept: must back off, NOT clamp throttle.
        let (reserved, probe) = {
            let mut state = pool.lock();
            let (r, p) = state.take_dials(1, Instant::now());
            state.reserve(r);
            drop(state);
            (r, p)
        };
        assert_eq!(reserved, 1);
        let opened = pool.open(pool.slot(probe), None, None, false).await;
        assert!(
            matches!(opened, Ok(None)),
            "connection limit refusal returns Ok(None)"
        );
        {
            let state = pool.lock();
            assert!(
                state.throttle.is_none(),
                "transient EOF must not clamp pool limit: {:?}",
                state.throttle
            );
            assert!(
                state.backoff.is_some(),
                "transient failure still paces retries"
            );
            assert_eq!(state.limit(config.max_connections), 4);
        }

        pool.abort();
        server.abort();
    }

    #[tokio::test]
    async fn explicit_connection_limit_still_throttles_pool_limit() {
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            first.write_all(b"200 ready\r\n").await.unwrap();
            first.flush().await.unwrap();
            let (mut second, _) = listener.accept().await.unwrap();
            second
                .write_all(b"502 too many connections\r\n")
                .await
                .unwrap();
            second.flush().await.unwrap();
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop(first);
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 4,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(8)).unwrap();
        pool.prewarm(1).await;
        assert_eq!(pool.live(), 1);

        let (reserved, probe) = {
            let mut state = pool.lock();
            let (r, p) = state.take_dials(1, Instant::now());
            state.reserve(r);
            drop(state);
            (r, p)
        };
        assert_eq!(reserved, 1);
        let opened = pool.open(pool.slot(probe), None, None, false).await;
        assert!(
            matches!(opened, Ok(None)),
            "connection limit refusal returns Ok(None)"
        );
        {
            let state = pool.lock();
            assert_eq!(
                state.throttle.map(|(limit, _)| limit),
                Some(1),
                "502 connection limit must clamp throttle to live connections"
            );
            assert_eq!(state.limit(config.max_connections), 1);
        }

        pool.abort();
        server.abort();
    }

    #[tokio::test]
    async fn greeting_timeout_and_non_refusal_status_do_not_throttle_pool_limit() {
        use tokio::io::AsyncWriteExt;

        // 1. Handshake timeout at Stage::Greeting: backs off, does not throttle, and
        //    still surfaces Error::Timeout to the breaker.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            first.write_all(b"200 ready\r\n").await.unwrap();
            first.flush().await.unwrap();
            // Connection 2 accepts TCP and never greets (Timeout at Stage::Greeting).
            let (second, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop((first, second));
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_millis(250),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 4,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(8)).unwrap();
        pool.prewarm(1).await;
        let (reserved, probe) = {
            let mut state = pool.lock();
            let (r, p) = state.take_dials(1, Instant::now());
            state.reserve(r);
            drop(state);
            (r, p)
        };
        assert_eq!(reserved, 1);
        let opened = pool.open(pool.slot(probe), None, None, false).await;
        assert!(matches!(opened, Err(Failure::Request(Error::Timeout))));
        {
            let state = pool.lock();
            let (throttled, backed_off) = (state.throttle.is_some(), state.backoff.is_some());
            drop(state);
            assert!(!throttled);
            assert!(backed_off);
        }
        pool.abort();
        server.abort();

        // 2. Pure unit check on `is_refusal`: only explicit ConnectionLimit / AuthRejected
        //    clamp immediately; raw unexplained 502/503 status, EOF and timeout do not.
        assert!(is_refusal(&Error::ConnectionLimit {
            code: 502,
            reply: "too many connections".into(),
        }));
        assert!(is_refusal(&Error::AuthRejected {
            code: 481,
            reply: "authentication failed".into(),
        }));
        assert!(!is_refusal(&Error::Status {
            code: 502,
            reply: "service unavailable".into(),
        }));
        assert!(!is_refusal(&Error::Status {
            code: 503,
            reply: "temporary error".into(),
        }));
        assert!(!is_refusal(&Error::Closed));
        assert!(!is_refusal(&Error::Timeout));
    }

    #[tokio::test]
    async fn repeated_silent_eof_after_backoff_throttles_pool_limit() {
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            first.write_all(b"200 ready\r\n").await.unwrap();
            first.flush().await.unwrap();
            // Connections 2 and 3 are accepted and silently closed (silent limit).
            for _ in 0..2 {
                let (dropped, _) = listener.accept().await.unwrap();
                drop(dropped);
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop(first);
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 4,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(8)).unwrap();
        pool.prewarm(1).await;

        let dial_one = || {
            let mut state = pool.lock();
            let (r, p) = state.take_dials(1, Instant::now());
            state.reserve(r);
            drop(state);
            assert_eq!(r, 1);
            p
        };

        // First silent EOF: backs off without clamping the pool limit.
        let p1 = dial_one();
        assert!(matches!(
            pool.open(pool.slot(p1), None, None, false).await,
            Ok(None)
        ));
        {
            let mut state = pool.lock();
            assert!(state.throttle.is_none());
            // Expire the backoff window so the second connect starts as a post-backoff retry.
            let backoff = state.backoff.as_mut().expect("backoff set");
            backoff.until = Instant::now();
            drop(state);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;

        // Second silent EOF after backoff: clamps pool limit to live connections (1).
        let p2 = dial_one();
        assert!(matches!(
            pool.open(pool.slot(p2), None, None, false).await,
            Ok(None)
        ));
        {
            let state = pool.lock();
            let throttled = state.throttle.map(|(limit, _)| limit);
            let limit = state.limit(config.max_connections);
            drop(state);
            assert_eq!(throttled, Some(1));
            assert_eq!(limit, 1);
        }

        pool.abort();
        server.abort();
    }

    #[tokio::test]
    async fn concurrent_post_backoff_eof_still_throttles_pool_limit() {
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (accepted_tx, accepted_rx) = oneshot::channel::<()>();
        let (drop_tx, drop_rx) = oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            first.write_all(b"200 ready\r\n").await.unwrap();
            first.flush().await.unwrap();
            // Connection 2 accepts TCP, waits for a sibling dial to extend backoff, then
            // closes silently (EOF at Stage::Greeting).
            let (second, _) = listener.accept().await.unwrap();
            let _ = accepted_tx.send(());
            let _ = drop_rx.await;
            drop(second);
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop(first);
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 4,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(8)).unwrap();
        pool.prewarm(1).await;

        // Seed an already-elapsed post-accept backoff within the same retry window
        // (`started < b.until + b.delay`).
        {
            let mut state = pool.lock();
            let now = Instant::now();
            state.back_off(now, now, true);
            state.backoff.as_mut().expect("backoff set").until = now;
            drop(state);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;

        let probe = {
            let mut state = pool.lock();
            let (r, p) = state.take_dials(1, Instant::now());
            state.reserve(r);
            drop(state);
            assert_eq!(r, 1);
            p
        };
        let dial = tokio::spawn(pool.open(pool.slot(probe), None, None, false));
        accepted_rx.await.unwrap();

        // Simulate a concurrent sibling dial failing at Tcp first and extending backoff.until
        // past `dial`'s start time before `dial` observes its post-accept EOF.
        {
            let mut state = pool.lock();
            let now = Instant::now();
            state.back_off(now, now, false);
            drop(state);
        }
        let _ = drop_tx.send(());
        assert!(matches!(dial.await.unwrap(), Ok(None)));
        {
            let state = pool.lock();
            let throttled = state.throttle.map(|(limit, _)| limit);
            drop(state);
            assert_eq!(throttled, Some(1));
        }

        pool.abort();
        server.abort();
    }

    #[tokio::test]
    async fn old_or_tcp_backoff_does_not_clamp_single_post_accept_eof() {
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            first.write_all(b"200 ready\r\n").await.unwrap();
            first.flush().await.unwrap();
            for _ in 0..2 {
                let (dropped, _) = listener.accept().await.unwrap();
                drop(dropped);
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
            drop(first);
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 4,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(8)).unwrap();
        pool.prewarm(1).await;

        let dial_one = || {
            let mut state = pool.lock();
            let (r, p) = state.take_dials(1, Instant::now());
            state.reserve(r);
            drop(state);
            assert_eq!(r, 1);
            p
        };

        // 1. A recent TCP-only backoff (`reached == false`) must NOT cause a single
        //    post-accept greeting EOF to clamp the pool.
        {
            let mut state = pool.lock();
            let now = Instant::now();
            state.back_off(now, now, false);
            state.backoff.as_mut().expect("backoff set").until = now;
            drop(state);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
        let p1 = dial_one();
        assert!(matches!(
            pool.open(pool.slot(p1), None, None, false).await,
            Ok(None)
        ));
        {
            let state = pool.lock();
            let throttled = state.throttle.is_some();
            drop(state);
            assert!(
                !throttled,
                "TCP-only backoff must not cause post-accept clamp"
            );
        }

        // 2. A stale post-accept backoff (`started >= b.until + b.delay`) must NOT cause
        //    a later single greeting EOF to clamp the pool.
        {
            let mut state = pool.lock();
            let now = Instant::now();
            let backoff = state.backoff.as_mut().expect("backoff set");
            backoff.reached = true;
            backoff.delay = Duration::from_millis(1);
            backoff.until = now;
            drop(state);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        let p2 = dial_one();
        assert!(matches!(
            pool.open(pool.slot(p2), None, None, false).await,
            Ok(None)
        ));
        {
            let state = pool.lock();
            let throttled = state.throttle.is_some();
            drop(state);
            assert!(!throttled, "stale backoff must not cause post-accept clamp");
        }

        pool.abort();
        server.abort();
    }

    #[tokio::test]
    async fn equal_load_worker_selection_rotates_across_connections() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 3,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(6)).unwrap();
        pool.prewarm(3).await;

        let mut picked = Vec::new();
        for _ in 0..6 {
            let Ok((_, load, _, id)) = pool.worker(true, None, None).await else {
                panic!("worker should be selected");
            };
            picked.push(id);
            drop(load);
        }
        assert_ne!(picked[0], picked[1]);
        assert_ne!(picked[1], picked[2]);
        assert_ne!(picked[0], picked[2]);
        assert_eq!(&picked[..3], &picked[3..]);
        pool.abort();
    }

    #[tokio::test]
    async fn worker_selection_deprioritizes_stalled_connection() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            // Accept two connections and stall any command sent to either so the real
            // worker task enters and remains in Phase::Reply.
            let mut tasks = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                tasks.push(tokio::spawn(async move {
                    stream.write_all(b"200 ready\r\n").await.unwrap();
                    let mut buf = [0u8; 256];
                    let _ = stream.read(&mut buf).await;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }));
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(tasks);
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(3),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 2,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Arc::new(Pool::new(endpoint, config, Downloads::new(8)).unwrap());
        pool.prewarm(2).await;

        // Dispatch a real STAT so one worker enters Phase::Reply and stalls past
        // STALL_SUSPECT_AGE (500 ms) while still inside reply_timeout (3 s).
        let stalled_req = tokio::spawn({
            let pool = Arc::clone(&pool);
            async move {
                pool.fetch(Command::Stat, "stall@test", &Tag::UNTRACKED)
                    .await
            }
        });
        let stalled_id = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let found = {
                    let state = pool.lock();
                    state
                        .workers
                        .iter()
                        .find(|w| w.link.is_suspected_stalled(STALL_SUSPECT_AGE))
                        .map(|w| w.link.id)
                };
                if let Some(id) = found {
                    return id;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("one worker should become suspected stalled in Reply");

        // Hold one load on the healthy worker so both workers have equal load == 1.
        let Ok((_, healthy_load, _, healthy_id)) = pool.worker(true, None, None).await else {
            panic!("healthy worker should be chosen");
        };
        assert_ne!(healthy_id, stalled_id);

        // Even with equal load, new requests pipeline onto the healthy socket.
        for _ in 0..3 {
            let Ok((_, load, _, picked)) = pool.worker(true, None, None).await else {
                panic!("healthy worker should be chosen");
            };
            assert_eq!(
                picked, healthy_id,
                "healthy socket must beat suspected-stalled one"
            );
            drop(load);
        }

        drop(healthy_load);
        stalled_req.abort();
        pool.abort();
        server.abort();
    }

    #[tokio::test]
    async fn stream_pipelines_on_live_connection_after_peer_connect_patience() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            // First connection greets right away; second hangs before greeting.
            let (mut first, _) = listener.accept().await.unwrap();
            first.write_all(b"200 ready\r\n").await.unwrap();
            let (_second, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(first);
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 2,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Arc::new(Pool::new(endpoint, config, Downloads::new(8)).unwrap());

        // Open and hold the first connection busy.
        let Ok((_, load1, _, id1)) = pool.worker(true, None, None).await else {
            panic!("first worker should open");
        };

        // Start a peer task that claims the second slot and hangs during handshake.
        let peer = tokio::spawn({
            let pool = Arc::clone(&pool);
            async move { pool.worker(false, None, None).await }
        });
        // Wait until the peer connect is in flight.
        tokio::time::timeout(Duration::from_secs(1), async {
            while pool.lock().connecting == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("peer connect should start");

        // Another stream request waits roughly PEER_CONNECT_PATIENCE (200 ms) rather
        // than the full 2 s connect timeout, then pipelines onto id1.
        let started = Instant::now();
        let Ok((_, load2, ahead, picked)) = pool.worker(true, None, None).await else {
            panic!("stream should pipeline on live worker");
        };
        let waited = started.elapsed();
        assert_eq!(picked, id1);
        assert_eq!(ahead, 1);
        assert!(
            waited >= Duration::from_millis(150) && waited < Duration::from_millis(900),
            "stream waited {waited:?}, expected near PEER_CONNECT_PATIENCE"
        );

        drop(load2);
        drop(load1);
        peer.abort();
        pool.abort();
        server.abort();
    }

    #[tokio::test]
    async fn fresh_hedge_fails_over_on_peer_connect_patience_before_fallback_timer() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            // First connection greets right away; second hangs before greeting.
            let (mut first, _) = listener.accept().await.unwrap();
            first.write_all(b"200 ready\r\n").await.unwrap();
            let (_second, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(first);
        });

        let endpoint = Endpoint::new(
            "127.0.0.1",
            port,
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 2,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Arc::new(Pool::new(endpoint, config, Downloads::new(8)).unwrap());

        // Hold the sole live connection busy; an unidentified hedge cannot pipeline on it.
        let Ok((_, load1, _, _)) = pool.worker(true, None, None).await else {
            panic!("first worker should open");
        };
        let peer = tokio::spawn({
            let pool = Arc::clone(&pool);
            async move { pool.worker(false, None, None).await }
        });
        tokio::time::timeout(Duration::from_secs(1), async {
            while pool.lock().connecting == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("peer connect should start");

        // The fallback timer is far away, so only peer patience can end these waits.
        let fresh = Fresh {
            avoid: None,
            fallback_at: tokio::time::Instant::now() + Duration::from_secs(5),
        };
        let started = Instant::now();
        assert!(
            matches!(
                pool.wait_fresh_ready(fresh, None, None).await,
                Err(Failure::Request(Error::Unavailable))
            ),
            "pre-wait fails over once peer patience expires with no fallback socket"
        );
        assert!(
            matches!(
                pool.worker(true, Some(fresh), None).await,
                Err(Failure::Request(Error::Unavailable))
            ),
            "worker() also fails over once peer patience expires with no fallback socket"
        );
        let waited = started.elapsed();
        assert!(
            waited < Duration::from_secs(1),
            "hedge waited {waited:?}, expected about two peer connect patience windows"
        );

        drop(load1);
        peer.abort();
        pool.abort();
        server.abort();
    }

    #[tokio::test]
    async fn fresh_hedge_waits_without_permit_and_falls_back_to_non_avoided_socket() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 2,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let downloads = Downloads::new(4);
        let pool = Arc::new(Pool::new(endpoint, config, Arc::clone(&downloads)).unwrap());
        pool.prewarm(2).await;

        let Ok((_, load1, _, id1)) = pool.worker(true, None, None).await else {
            panic!("first worker should open");
        };
        let Ok((_, load2, _, id2)) = pool.worker(true, None, None).await else {
            panic!("second worker should open");
        };
        assert_ne!(id1, id2);

        // Fresh hedge avoiding id1 waits until fallback_at without holding a download
        // permit, then falls back onto id2. Use a 200 ms window for generous CI margin.
        let fallback_at = tokio::time::Instant::now() + Duration::from_millis(200);
        let fresh = Fresh {
            avoid: Some(id1),
            fallback_at,
        };
        let wait_task = tokio::spawn({
            let pool = Arc::clone(&pool);
            async move { pool.wait_fresh_ready(fresh, None, None).await }
        });
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert!(
            !wait_task.is_finished(),
            "hedge should still be waiting for an idle socket"
        );
        assert_eq!(
            downloads.available_permits(),
            4,
            "pre-wait must not hold a download permit"
        );
        assert!(
            wait_task.await.unwrap().is_ok(),
            "fallback arms once fallback_at elapses"
        );

        let Ok((_, hedge_load, _, picked)) = pool.worker(true, Some(fresh), None).await else {
            panic!("hedge should fall back to id2");
        };
        assert_eq!(picked, id2, "hedge must avoid id1 and pipeline onto id2");

        // Waking early when a non-avoided worker becomes idle before fallback_at.
        let long_fresh = Fresh {
            avoid: Some(id1),
            fallback_at: tokio::time::Instant::now() + Duration::from_secs(5),
        };
        let early_wait = tokio::spawn({
            let pool = Arc::clone(&pool);
            async move { pool.wait_fresh_ready(long_fresh, None, None).await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!early_wait.is_finished());
        drop(hedge_load);
        drop(load2);
        let woken = tokio::time::timeout(Duration::from_millis(500), early_wait)
            .await
            .expect("pre-wait should wake as soon as id2 becomes idle")
            .unwrap();
        assert!(
            woken.is_ok(),
            "idle non-avoided socket satisfies wait_fresh_ready"
        );

        drop(load1);
        pool.abort();
    }

    #[tokio::test]
    async fn fresh_hedge_returns_unavailable_when_only_avoided_socket_exists() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 1,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(4)).unwrap();
        let Ok((_, load1, _, id1)) = pool.worker(true, None, None).await else {
            panic!("sole worker should open");
        };

        let fresh = Fresh {
            avoid: Some(id1),
            fallback_at: tokio::time::Instant::now() + FRESH_FALLBACK_WAIT,
        };
        assert!(
            matches!(
                pool.wait_fresh_ready(fresh, None, None).await,
                Err(Failure::Request(Error::Unavailable))
            ),
            "a single-socket pool whose only worker is avoided cannot rescue it"
        );
        assert!(
            matches!(
                pool.worker(true, Some(fresh), None).await,
                Err(Failure::Request(Error::Unavailable))
            ),
            "worker() also rejects pipelining onto the sole avoided socket"
        );

        drop(load1);
        pool.abort();
    }

    #[tokio::test]
    async fn fresh_hedge_fails_fast_during_connect_backoff_when_only_avoided_socket_is_live() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 2,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(4)).unwrap();
        let Ok((_, load1, _, id1)) = pool.worker(true, None, None).await else {
            panic!("first worker should open");
        };

        // Hold spare dials in a long connect backoff while only the avoided socket is live.
        {
            let mut state = pool.lock();
            let now = Instant::now();
            state.back_off(now, now, false);
            state.backoff.as_mut().expect("backoff set").until = now + Duration::from_secs(10);
        }

        let fresh = Fresh {
            avoid: Some(id1),
            fallback_at: tokio::time::Instant::now() + Duration::from_millis(50),
        };
        let started = Instant::now();
        assert!(
            matches!(
                pool.wait_fresh_ready(fresh, None, None).await,
                Err(Failure::Request(Error::Unavailable))
            ),
            "pre-wait must fail fast at fallback_at instead of sitting through connect backoff"
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "wait_fresh_ready waited {:?}",
            started.elapsed()
        );
        assert!(
            matches!(
                pool.worker(true, Some(fresh), None).await,
                Err(Failure::Request(Error::Unavailable))
            ),
            "worker() must also fail fast instead of holding a permit across connect backoff"
        );

        drop(load1);
        pool.abort();
    }

    #[tokio::test]
    async fn non_fresh_request_yields_last_idle_connection_to_waiting_fresh_hedge() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 2,
            pipeline_depth: 4,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(8)).unwrap();
        pool.prewarm(2).await;

        // Hold one worker busy; leave the other idle.
        let Ok((_, busy_load, _, busy_id)) = pool.worker(true, None, None).await else {
            panic!("first worker should be chosen");
        };
        let waiting_hedge = FreshWaiter::enter(&pool, None);

        // Regular stream request should pipeline onto the busy healthy socket instead of
        // taking the last idle socket reserved for the waiting hedge.
        let Ok((_, regular_load, ahead, picked)) = pool.worker(true, None, None).await else {
            panic!("regular stream should pipeline onto busy worker");
        };
        assert_eq!(picked, busy_id);
        assert_eq!(ahead, 1);
        drop(regular_load);
        drop(waiting_hedge);

        // A hedge that avoids the last idle socket cannot use it, so it is not reserved.
        let idle_id = pool
            .lock()
            .workers
            .iter()
            .find(|w| w.load.load(Ordering::Relaxed) == 0)
            .map(|w| w.link.id)
            .expect("one worker should be idle");
        let _avoiding_hedge = FreshWaiter::enter(&pool, Some(idle_id));
        let Ok((_, regular_load, ahead, picked)) = pool.worker(true, None, None).await else {
            panic!("regular stream should take the idle worker");
        };
        assert_eq!(picked, idle_id);
        assert_eq!(ahead, 0);

        drop(regular_load);
        drop(busy_load);
        pool.abort();
    }

    #[tokio::test]
    async fn has_fresh_fallback_accepts_sole_idle_socket_but_rejects_sole_busy_socket() {
        let server = crate::vendor::testkit::LoopbackServer::start(Vec::new())
            .await
            .unwrap();
        let endpoint = Endpoint::new(
            "127.0.0.1",
            server.addr().port(),
            crate::vendor::nntp::TlsMode::Plain,
            None,
            Duration::from_secs(2),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 1,
            pipeline_depth: 2,
            idle_timeout: Duration::from_secs(60),
            min_connections: 0,
        };
        let pool = Pool::new(endpoint, config, Downloads::new(4)).unwrap();

        let Ok((_, load, _, id)) = pool.worker(true, None, None).await else {
            panic!("sole worker should open");
        };
        assert!(
            !pool.has_fresh_fallback(None, STALL_SUSPECT_AGE, None),
            "sole busy socket must be rejected when avoided id is unknown"
        );
        assert!(
            !pool.has_fresh_fallback(Some(id), STALL_SUSPECT_AGE, None),
            "avoided busy socket must be rejected"
        );

        drop(load);
        assert!(
            pool.has_fresh_fallback(None, STALL_SUSPECT_AGE, None),
            "sole recovered idle socket must be accepted when avoided id is unknown"
        );
        assert!(
            !pool.has_fresh_fallback(Some(id), STALL_SUSPECT_AGE, None),
            "avoided socket must still be rejected even when idle"
        );

        pool.abort();
    }

    #[test]
    fn a_worker_started_during_runtime_shutdown_releases_its_slot() {
        let live = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let server = live
            .block_on(crate::vendor::testkit::LoopbackServer::start(Vec::new()))
            .unwrap();
        let pool = login_pool(server.addr().port(), 2);
        let conn = live.block_on(Connection::connect(&pool.endpoint)).unwrap();
        let dead = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let handle = dead.handle().clone();
        drop(dead);
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _entered = handle.enter();
            let slot = pool.slot(None);
            let mut state = pool.lock();
            state.reserve(1);
            let keep = Arc::clone(&pool.keep);
            let started = slot.start(
                state,
                conn,
                pool.config,
                None,
                "h".into(),
                None,
                false,
                keep,
            );
            let refused = matches!(started, Err(Failure::Request(Error::Closed)));
            let state = pool.lock();
            let _ = done.send((refused, state.slots, state.connecting));
        });
        // Never joined: the failure is a deadlock.
        let ended = finished.recv_timeout(Duration::from_secs(5));
        assert_eq!(ended, Ok((true, 0, 0)));
    }
}
