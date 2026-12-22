use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::release::ReleaseKey;

const LASTS: Duration = Duration::from_mins(5);

/// Releases a read has just failed on. A large article is streamed before its checksum is
/// known, so asking again would stream the same damaged copy; these are read whole, which
/// lets a damaged copy fail over to another provider first.
#[derive(Default)]
pub struct Distrust(Mutex<HashMap<ReleaseKey, Instant>>);

impl Distrust {
    pub fn add(&self, key: &ReleaseKey) {
        let mut failed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        failed.retain(|_, at| at.elapsed() < LASTS);
        failed.insert(key.clone(), Instant::now());
    }

    pub fn holds(&self, key: &ReleaseKey) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .is_some_and(|at| at.elapsed() < LASTS)
    }
}
