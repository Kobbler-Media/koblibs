//! A provider restarts TCP slow start on a connection left idle, which at a 210 ms round
//! trip turns a 0.23 s article into 1.25 s. Measured on one large provider, a STAT every
//! 250 ms keeps the window open and one every second does not. So while someone watches, a
//! few idle connections that have just moved data get one, and downloads leave them alone.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use crate::vendor::core::wait::now_ns;

use crate::vendor::nntp::connection::Link;

/// Idle connections kept warm for playback, up to a quarter of the pool.
const KEPT: usize = 4;
pub(crate) const KEEP_EVERY: Duration = Duration::from_millis(250);
/// Since its last byte a connection still counts as warm.
const WARM_FOR: Duration = Duration::from_secs(1);
/// Since its last byte a connection can still join: later, the window has collapsed and a
/// STAT would keep nothing.
const JOIN_WITHIN: Duration = Duration::from_millis(500);
/// A viewer or a full pool counts this long after it was last seen.
const ACTIVE_FOR: Duration = Duration::from_secs(10);

pub(crate) fn is_warm(link: &Link) -> bool {
    link.since_byte().is_some_and(|age| age <= WARM_FOR)
}

#[derive(Debug)]
pub(crate) struct Warm {
    last_play: AtomicU64,
    last_filled: AtomicU64,
    kept: AtomicUsize,
    target: usize,
}

fn lately(stamp: &AtomicU64) -> bool {
    let last = stamp.load(Ordering::Relaxed);
    last > 0 && Duration::from_nanos(now_ns().saturating_sub(last)) < ACTIVE_FOR
}

impl Warm {
    pub(crate) fn new(connections: usize) -> Arc<Self> {
        Arc::new(Self {
            last_play: AtomicU64::new(0),
            last_filled: AtomicU64::new(0),
            kept: AtomicUsize::new(0),
            target: KEPT.min(connections / 4),
        })
    }

    pub(crate) fn played(&self) {
        self.last_play.store(now_ns(), Ordering::Relaxed);
    }

    /// A download has filled the pool but for the slot it leaves free.
    pub(crate) fn filled(&self) {
        self.last_filled.store(now_ns(), Ordering::Relaxed);
    }

    pub(crate) fn playing(&self) -> bool {
        lately(&self.last_play)
    }

    /// Idle or unopened connections downloads leave free.
    pub(crate) fn spare(&self) -> usize {
        if self.playing() {
            self.target.max(1)
        } else {
            1
        }
    }

    /// Connections to keep now: a few for someone watching, and one beside a download
    /// that fills the pool, for whoever starts to. None on a small pool.
    pub(crate) fn wanted(&self) -> usize {
        if self.playing() {
            self.target
        } else if lately(&self.last_filled) {
            self.target.min(1)
        } else {
            0
        }
    }

    /// Read-ahead is what the viewer sees next, so on a small pool it gives up less.
    pub(crate) fn wanted_by_read_ahead(&self, connections: usize) -> usize {
        self.wanted().min(connections / 8)
    }

    pub(crate) fn too_many(&self) -> bool {
        self.kept.load(Ordering::Relaxed) > self.wanted()
    }

    pub(crate) fn may_keep(&self, link: &Link) -> bool {
        self.wanted() > 0 && link.since_byte().is_some_and(|age| age <= JOIN_WITHIN)
    }

    pub(crate) fn keep(self: &Arc<Self>) -> Option<Kept> {
        self.kept
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |kept| {
                (kept < self.wanted()).then_some(kept + 1)
            })
            .ok()?;
        Some(Kept(Arc::clone(self)))
    }
}

/// One connection's place among those kept, given up when it has real work.
pub(crate) struct Kept(Arc<Warm>);

impl Drop for Kept {
    fn drop(&mut self) {
        self.0.kept.fetch_sub(1, Ordering::Relaxed);
    }
}
