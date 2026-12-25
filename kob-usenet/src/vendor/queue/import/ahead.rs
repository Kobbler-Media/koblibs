//! Articles a later step is likely to read, asked for while earlier ones are on their way.
//!
//! A step waits for its slowest article, so asking step by step adds those waits up.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::vendor::archive::rar;
use crate::vendor::nntp::{Body, Expect};
use tokio::task::JoinHandle;

use super::{Job, Volume, walk};

/// Bodies stay whole until a step takes them.
const MOST: usize = 64;
/// Later headers guessed per volume.
const HEADERS: u64 = 8;

/// From the header of `entry` at `header` to the next one, if the member were whole here.
pub(super) fn stride(entry: &rar::Entry, header: u64) -> u64 {
    let len = entry.data.start.saturating_sub(header);
    entry.size.unwrap_or(0).saturating_add(len)
}

/// Where the RAR headers from `next` on lie in a volume of `size` bytes. All but the first
/// are guesses: an archive of archives holds members of one size, but for a few small ones.
fn headers(next: u64, stride: u64, size: u64) -> impl Iterator<Item = u64> {
    (0..HEADERS)
        .map_while(move |n| stride.checked_mul(n)?.checked_add(next))
        .take_while(move |&at| at < size)
}

/// The segments holding the headers after the ones in a RAR volume's first article.
pub(super) fn later_headers(first: &Body) -> Vec<usize> {
    let part = first.data.len() as u64;
    let Some(scan) = walk(&first.data).filter(|_| first.offset == 0) else {
        return Vec::new();
    };
    headers(scan.resume, scan.stride, first.file_size)
        .filter_map(|at| usize::try_from(at / part).ok())
        .filter(|&index| index > 0)
        .collect()
}

/// Dropped with its import, which also ends the request.
struct Asked(JoinHandle<Option<Body>>);

impl Drop for Asked {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
pub(super) struct Ahead(Mutex<HashMap<String, Asked>>);

impl Job {
    pub(super) fn ask_ahead(&self, id: &str) {
        let Some(ahead) = &self.ahead else {
            return;
        };
        if self.bodies().entries.contains_key(id) {
            return;
        }
        let mut asked = ahead.0.lock().unwrap_or_else(PoisonError::into_inner);
        if id.is_empty() || asked.len() >= MOST || asked.contains_key(id) {
            return;
        }
        let (client, requests) = (Arc::clone(&self.client), Arc::clone(&self.requests));
        let (workload, article) = (self.workload, id.to_owned());
        let task = tokio::spawn(async move {
            let _slot = requests.acquire().await.ok()?;
            let body = client.body_with(&article, workload, None, None, None);
            body.await.ok()
        });
        asked.insert(id.to_owned(), Asked(task));
    }

    pub(super) fn ask_headers(&self, volume: &Volume, next: u64, stride: u64) {
        let plain = volume.crypt.is_none() && volume.slices.is_empty();
        if self.ahead.is_none() || !plain {
            return;
        }
        for at in headers(next, stride, volume.size()) {
            let parts = volume.part(at..at + 1, false).unwrap_or_default();
            for segment in parts.iter().flat_map(|p| &p.segments.items) {
                self.ask_ahead(&segment.id);
            }
        }
    }

    /// The body asked for ahead. `None` leaves the caller to ask for itself: nothing was
    /// asked, the request failed, or its answer is not the article expected.
    pub(super) async fn taken_ahead(&self, id: &str, expect: Option<Expect>) -> Option<Body> {
        let asked = &self.ahead.as_ref()?.0;
        let mut asked = asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id)?;
        let body = (&mut asked.0).await.ok()??;
        expect.is_none_or(|e| e.admits_body(&body)).then_some(body)
    }
}
