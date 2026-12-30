use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Instant;

use crate::Purpose;
use crate::vendor::core::trace::{Causes, Event, Trace};

/// Events kept per reader: whole for a seek, the first and last of a long play.
pub const EVENTS: usize = 4096;

/// The latest events of the article the reader is waiting for, with their age.
const EXPLAINED: usize = 24;

/// Where the article requests of finished readers spent their time.
#[derive(Default)]
pub struct StreamWaits {
    play: Mutex<Causes>,
    cache: Mutex<Causes>,
}

impl StreamWaits {
    const fn of(&self, purpose: Purpose) -> Option<&Mutex<Causes>> {
        match purpose {
            Purpose::Play => Some(&self.play),
            Purpose::Cache => Some(&self.cache),
            Purpose::Warm => None,
        }
    }

    pub fn record(&self, purpose: Purpose, trace: &Trace) {
        if let Some(waits) = self.of(purpose) {
            waits
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .add_waits(&trace.records().0);
        }
    }

    pub fn total(&self, purpose: Purpose) -> Causes {
        self.of(purpose).map_or_else(Causes::default, |waits| {
            *waits.lock().unwrap_or_else(PoisonError::into_inner)
        })
    }
}

/// What became of the requests for the article the reader waits for, oldest first.
pub fn explain(trace: &Trace) -> String {
    let now = trace.at_ns(Instant::now());
    let (records, _) = trace.records();
    let awaited = records.iter().rev().find_map(|r| match r.event {
        Event::Blocked { segment } => Some(segment),
        _ => None,
    });
    let Some(awaited) = awaited else {
        return "nothing asked for".to_owned();
    };
    let events: Vec<_> = records
        .iter()
        .filter(|r| match r.event {
            Event::Segment { segment, .. }
            | Event::Hedge { segment }
            | Event::Rescue { segment, .. }
            | Event::Partial { segment } => segment == awaited,
            _ => false,
        })
        .collect();
    let mut told = format!("article {awaited}");
    for record in &events[events.len().saturating_sub(EXPLAINED)..] {
        let age = now.saturating_sub(record.at_ns) / 1_000_000;
        let _ = match record.event {
            Event::Segment { hedge, step, .. } => {
                let who = if hedge { "hedge " } else { "" };
                write!(told, "; -{age}ms {who}{step:?}")
            }
            event => write!(told, "; -{age}ms {event:?}"),
        };
    }
    told
}
