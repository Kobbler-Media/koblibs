use std::sync::Mutex;
use std::sync::PoisonError;

use crate::Purpose;
use crate::vendor::core::trace::{Causes, Trace};

/// Events kept per reader: whole for a seek, the first and last of a long play.
pub const EVENTS: usize = 4096;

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
