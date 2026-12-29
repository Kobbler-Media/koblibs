use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use tokio::time::Instant;
use tracing::debug;

use crate::Rate;

const FIRST_PAUSE: Duration = Duration::from_secs(30);
const LONGEST_GUESS: Duration = Duration::from_secs(60 * 60);
/// A service that asks for longer is taken at its word up to here.
const LONGEST_PAUSE: Duration = Duration::from_secs(12 * 60 * 60);

/// The service asked for fewer requests, and this long is left of leaving it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("it is rate limiting us, so it is left alone for another {}s", .0.as_secs())]
pub struct Paused(pub Duration);

#[derive(Default)]
struct Service {
    /// When the turns given out so far are used up.
    used_until: Option<Instant>,
    paused_until: Option<Instant>,
    /// In a row.
    refusals: u32,
}

impl Service {
    fn paused(&self, now: Instant) -> Option<Paused> {
        let left = self.paused_until?.checked_duration_since(now)?;
        (!left.is_zero()).then_some(Paused(left))
    }

    fn take_turn(&mut self, rate: Rate, now: Instant) -> Instant {
        let used = self.used_until.map_or(now, |used| used.max(now));
        if rate.every.is_zero() {
            self.used_until = Some(used);
            return now;
        }
        self.used_until = Some(used + rate.every);
        now.max(used.checked_sub(rate.slack()).unwrap_or(now))
    }
}

/// What is known of each service, by any name its callers agree on. Clones share it.
#[derive(Clone, Default)]
pub struct Pace {
    services: Arc<Mutex<HashMap<String, Service>>>,
}

impl Pace {
    /// The one everything in the process goes through. Apart per runtime, of which a server has
    /// one and every test its own.
    pub fn shared() -> Self {
        static SHARED: LazyLock<Mutex<HashMap<Option<tokio::runtime::Id>, Pace>>> =
            LazyLock::new(Mutex::default);
        let runtime = tokio::runtime::Handle::try_current().ok().map(|h| h.id());
        let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        shared.entry(runtime).or_default().clone()
    }

    fn services(&self) -> MutexGuard<'_, HashMap<String, Service>> {
        self.services.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the service may be asked. A pause with more than `patience` left fails at
    /// once instead.
    pub async fn turn(&self, service: &str, rate: Rate, patience: Duration) -> Result<(), Paused> {
        let mut at = None;
        loop {
            let wait_until = {
                let now = Instant::now();
                let mut services = self.services();
                let known = services.entry(service.to_string()).or_default();
                match known.paused(now) {
                    Some(paused) if paused.0 > patience => return Err(paused),
                    Some(paused) => now + paused.0,
                    None => {
                        let at = *at.get_or_insert_with(|| known.take_turn(rate, now));
                        if at <= now {
                            return Ok(());
                        }
                        at
                    }
                }
            };
            // Looked at again afterwards: the service may have refused someone else meanwhile.
            tokio::time::sleep_until(wait_until).await;
        }
    }

    pub fn paused(&self, service: &str) -> Option<Paused> {
        self.services().get(service)?.paused(Instant::now())
    }

    /// Takes note of an answer. Gives the pause when the service wants fewer requests.
    pub fn note(&self, service: &str, status: StatusCode, headers: &HeaderMap) -> Option<Paused> {
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Some(self.refused(service, retry_after(headers)));
        }
        if status.is_success() {
            let mut services = self.services();
            let known = services.entry(service.to_string()).or_default();
            if known.paused(Instant::now()).is_none() {
                known.refusals = 0;
            }
        }
        None
    }

    /// Starts a pause as long as the service asked for, or longer each time when it didn't say.
    pub fn refused(&self, service: &str, asked: Option<Duration>) -> Paused {
        let now = Instant::now();
        let mut services = self.services();
        let known = services.entry(service.to_string()).or_default();
        let under_way = known.paused(now);
        // Requests sent together are refused together, which counts once.
        if under_way.is_none() {
            known.refusals += 1;
        }
        let guess = || FIRST_PAUSE * 2u32.pow((known.refusals - 1).min(10));
        let pause = match (asked, under_way) {
            (Some(asked), under_way) => {
                let left = under_way.map_or(Duration::ZERO, |paused| paused.0);
                asked.min(LONGEST_PAUSE).max(left)
            }
            (None, Some(paused)) => paused.0,
            (None, None) => guess().min(LONGEST_GUESS),
        };
        debug!(service, seconds = pause.as_secs(), "Rate limited");
        known.paused_until = Some(now + pause);
        Paused(pause)
    }
}

/// Written as seconds or as a date.
pub fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    let left = at.signed_duration_since(chrono::Utc::now());
    Some(left.to_std().unwrap_or_default())
}
