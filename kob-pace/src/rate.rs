use std::time::Duration;

/// How often a service may be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub(crate) every: Duration,
    pub(crate) burst: u32,
}

impl Rate {
    /// As often as anyone likes, though a service that refuses is still left alone.
    pub const UNLIMITED: Self = Self::every(Duration::ZERO);

    /// Evenly spaced, for sites that count quick requests against a visitor.
    pub const fn every(every: Duration) -> Self {
        Self { every, burst: 1 }
    }

    /// Up to a minute's worth at once, then as they come free, for services with a quota.
    pub const fn per_minute(count: u32) -> Self {
        let count = if count == 0 { 1 } else { count };
        Self {
            every: Duration::from_nanos(60_000_000_000 / count as u64),
            burst: count,
        }
    }

    pub(crate) fn slack(self) -> Duration {
        self.every * (self.burst - 1)
    }
}
