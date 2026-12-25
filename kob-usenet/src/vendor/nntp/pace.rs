//! How quickly each provider answers right now, so providers on one level share the work
//! by speed and a stalled one stops getting it long before its requests time out.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::vendor::nntp::sim::Instant;

/// Differences below this are noise: providers this fast are ranked by load alone.
const FLOOR: f64 = 0.05;
/// About the longest a request lives before its read budget ends.
const CEILING: f64 = 30.0;
/// Weight of a new sample against the estimate.
const WEIGHT: f64 = 0.15;
/// An estimate nobody refreshes halves this often, so a slow provider is tried again.
const HALF_LIFE: f64 = 15.0;
/// Half-life for ranking: a job starting after a quiet spell goes to whoever was quick last,
/// and the others are tried again with the work that one has no room for.
const MEMORY: f64 = 300.0;
/// A provider is sluggish past both this and [`RATIO`] times the best on its level.
const SLUGGISH: f64 = 1.0;
const RATIO: f64 = 4.0;
/// Requests a provider last seen sluggish gets at a time until one of them is quick.
const PROBES: usize = 2;
/// A cold login to a distant provider takes over a second.
const CONNECT_PATIENCE: Duration = Duration::from_millis(2500);

pub(crate) struct Pace {
    epoch: Instant,
    state: Mutex<State>,
}

/// In seconds; instants count from [`Pace::epoch`].
#[derive(Default)]
struct State {
    estimate: f64,
    sampled: Option<f64>,
    waiting: usize,
    /// Sum of the waiting requests' start times.
    started: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Served,
    /// Missing, damaged or failed: a round trip spent for nothing.
    Fruitless,
    /// The caller left, or it was only a check: counts when it took longer than expected.
    Left,
}

/// Where a request is, for the caller that watches it get stuck.
#[derive(Default)]
pub(crate) struct Place(Mutex<Option<(u16, Option<Instant>)>>);

impl Place {
    pub(crate) fn moved_to(&self, provider: u16) {
        *self.lock() = Some((provider, None));
    }

    pub(crate) fn connecting(&self) {
        if let Some((_, since)) = &mut *self.lock() {
            *since = Some(Instant::now());
        }
    }

    pub(crate) fn connected(&self) {
        if let Some((_, since)) = &mut *self.lock() {
            *since = None;
        }
    }

    pub(crate) fn provider(&self) -> Option<u16> {
        self.lock().map(|(provider, _)| provider)
    }

    pub(crate) fn is_connecting(&self) -> bool {
        self.lock().is_some_and(|(_, since)| since.is_some())
    }

    /// For longer than any provider takes.
    pub(crate) fn is_waiting_to_connect(&self) -> bool {
        self.lock()
            .and_then(|(_, since)| since)
            .is_some_and(|since| since.elapsed() > CONNECT_PATIENCE)
    }

    fn lock(&self) -> MutexGuard<'_, Option<(u16, Option<Instant>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One request in flight. Its age counts against the provider until it ends.
pub(crate) struct Waiting {
    pace: Arc<Pace>,
    started: f64,
}

/// Per priority level, the response time past which a provider is sluggish.
pub(crate) type Limits = BTreeMap<u32, f64>;

impl Default for Pace {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            state: Mutex::default(),
        }
    }
}

impl Pace {
    pub(crate) fn begin(self: &Arc<Self>) -> Waiting {
        let started = self.now();
        let mut state = self.lock();
        state.waiting += 1;
        state.started += started;
        drop(state);
        Waiting {
            pace: Arc::clone(self),
            started,
        }
    }

    /// Expected seconds until this provider delivers an article.
    pub(crate) fn expected(&self) -> f64 {
        self.lock().expected(self.now())
    }

    /// Like [`expected`](Self::expected), but slow to forget; for ranking.
    pub(crate) fn remembered(&self) -> f64 {
        self.lock().remembered(self.now())
    }

    pub(crate) fn is_sluggish(&self, limit: f64) -> bool {
        self.lock().is_sluggish(limit, self.now())
    }

    fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The limit a level's quickest provider sets for the others.
pub(crate) fn limit(best: f64) -> f64 {
    (best * RATIO).max(SLUGGISH)
}

/// Ranks by speed and lets load decide between providers about as fast: a full pool costs
/// twice an idle one.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
// Under a minute in microseconds, times at most a few thousand.
pub(crate) fn cost(expected: f64, busy_permille: usize) -> u64 {
    (expected * 1e6) as u64 * (1000 + busy_permille as u64)
}

impl State {
    fn faded(&self, now: f64, half_life: f64) -> f64 {
        self.sampled.map_or(0.0, |at| {
            self.estimate * 0.5_f64.powf((now - at).max(0.0) / half_life)
        })
    }

    /// Mean age of the requests still waiting.
    #[allow(clippy::cast_precision_loss)] // Requests in flight, far below 2^52.
    fn age(&self, now: f64) -> f64 {
        if self.waiting == 0 {
            0.0
        } else {
            now - self.started / self.waiting as f64
        }
    }

    fn expected(&self, now: f64) -> f64 {
        self.faded(now, HALF_LIFE)
            .max(self.age(now))
            .clamp(FLOOR, CEILING)
    }

    fn remembered(&self, now: f64) -> f64 {
        self.faded(now, MEMORY)
            .max(self.age(now))
            .clamp(FLOOR, CEILING)
    }

    fn is_sluggish(&self, limit: f64, now: f64) -> bool {
        self.expected(now) > limit || (self.estimate > limit && self.waiting >= PROBES)
    }

    fn sample(&mut self, end: End, took: f64, now: f64) {
        let current = self.faded(now, HALF_LIFE);
        let took = match end {
            End::Served => took,
            End::Fruitless => took.max(2.0 * current.max(FLOOR)),
            End::Left if took > current => took,
            End::Left => return,
        }
        .min(CEILING);
        self.estimate = if self.sampled.is_some() {
            WEIGHT.mul_add(took - current, current)
        } else {
            took
        };
        self.sampled = Some(now);
    }
}

impl Waiting {
    pub(crate) fn end(self, end: End) {
        let now = self.pace.now();
        self.pace.lock().sample(end, now - self.started, now);
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut state = self.pace.lock();
        state.waiting -= 1;
        // Restarted at zero so rounding never adds up.
        state.started = if state.waiting == 0 {
            0.0
        } else {
            state.started - self.started
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampled(samples: &[(End, f64)]) -> State {
        let mut state = State::default();
        for &(end, took) in samples {
            state.sample(end, took, 0.0);
        }
        state
    }

    #[test]
    fn waiting_requests_count_before_they_end() {
        let mut state = sampled(&[(End::Served, 0.2)]);
        state.waiting = 4;
        assert!(!state.is_sluggish(1.0, 0.9));
        assert!(state.is_sluggish(1.0, 1.1));
    }

    #[test]
    fn a_sluggish_provider_is_probed_after_a_while_and_one_quick_answer_clears_it() {
        let mut state = sampled(&[(End::Fruitless, 8.0)]);
        assert!(state.is_sluggish(1.0, 1.0));
        let later = 60.0;
        assert!(!state.is_sluggish(1.0, later));
        state.waiting = PROBES;
        state.started = later * 2.0;
        assert!(state.is_sluggish(1.0, later));
        state.sample(End::Served, 0.2, later);
        assert!(!state.is_sluggish(1.0, later));
    }

    #[test]
    fn after_a_quiet_minute_the_slow_provider_is_still_asked_second() {
        let slow = sampled(&[(End::Served, 8.0)]);
        let quick = sampled(&[(End::Served, 0.3)]);
        assert!(!slow.is_sluggish(1.0, 60.0));
        assert!(slow.remembered(60.0) > quick.remembered(60.0));
        assert!((slow.remembered(7200.0) - quick.remembered(7200.0)).abs() < 1e-9);
    }

    #[test]
    fn a_quick_miss_does_not_look_fast() {
        let missing = sampled(&[(End::Fruitless, 0.01); 20]);
        let serving = sampled(&[(End::Served, 0.06); 20]);
        assert!(missing.expected(0.0) > serving.expected(0.0));
    }

    #[test]
    fn a_caller_that_leaves_early_says_nothing() {
        let state = sampled(&[(End::Served, 0.5), (End::Left, 0.1)]);
        assert!((state.expected(0.0) - 0.5).abs() < 1e-9);
        let state = sampled(&[(End::Served, 0.5), (End::Left, 5.0)]);
        assert!(state.expected(0.0) > 0.5);
    }
}
