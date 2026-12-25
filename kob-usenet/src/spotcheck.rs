//! Asks whether a sample of a release's articles still exists.
//!
//! An article that is there is confirmed by the first server asked. One that is gone needs a
//! no from every server in turn, which takes seconds, so the answers still missing are the
//! ones that matter. A new release is therefore asked about while its layout is being read.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use tokio::sync::Notify;

use crate::health::HealthSample;
use crate::vendor::nntp::{Client, Error, Workload};
use crate::vendor::queue::names::{self, Kind};
use crate::vendor::queue::nzb::Nzb;

/// Enough that one episode of a season pack gets its share.
const SAMPLE: usize = 160;
/// Beside an import, which needs connections of its own.
const CONCURRENCY: usize = 24;
/// A server at its connection limit answers again within a second or two.
const ATTEMPTS: u32 = 4;
const BACKOFF: Duration = Duration::from_millis(500);
/// How long a viewer waits for answers the import did not outlast.
const PATIENCE: Duration = Duration::from_millis(1500);
const DOUBTED_PATIENCE: Duration = Duration::from_secs(4);
/// One answer in this many may stay out once the others are in and nothing has come for
/// `QUIET`: a slow server, not damage.
const STRAGGLERS: usize = 64;
const QUIET: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    Awaited,
    Found,
    Missing,
    Unknown,
}

pub struct Spotcheck {
    answers: Mutex<HashMap<String, Answer>>,
    answered: Notify,
}

impl Spotcheck {
    pub fn of_release(client: &Arc<Client>, nzb: &Nzb, workload: Workload) -> Arc<Self> {
        let ids: Vec<&str> = nzb
            .files
            .iter()
            .filter(|f| names::classify(f.name()) != Kind::Par2)
            .flat_map(|f| unread(&f.segments))
            .map(|s| s.id.as_str())
            .collect();
        let picked = spread(ids.len(), SAMPLE).map(|i| ids[i].to_owned());
        Self::start(client, picked.collect(), workload, CONCURRENCY)
    }

    pub fn start(
        client: &Arc<Client>,
        ids: Vec<String>,
        workload: Workload,
        concurrency: usize,
    ) -> Arc<Self> {
        let answers = ids.iter().map(|id| (id.clone(), Answer::Awaited)).collect();
        let check = Arc::new(Self {
            answers: Mutex::new(answers),
            answered: Notify::new(),
        });
        let (client, asking) = (Arc::clone(client), Arc::clone(&check));
        tokio::spawn(async move {
            stream::iter(ids)
                .for_each_concurrent(concurrency, |id| {
                    let (client, asking) = (&client, &asking);
                    async move {
                        let answer = ask(client, &id, workload).await;
                        asking.lock().insert(id, answer);
                        asking.answered.notify_waiters();
                    }
                })
                .await;
        });
        check
    }

    pub fn covers(&self, articles: &HashSet<&str>) -> usize {
        self.count(articles, |_| true)
    }

    /// The answers about `articles`: at the first missing one, or once no more are worth
    /// waiting for. An article one server lacks gets longer, as the others are still asked.
    pub async fn verdict(&self, client: &Client, articles: &HashSet<&str>) -> HealthSample {
        let since = Instant::now();
        loop {
            let answered = self.answered.notified();
            let awaited = self.awaited(articles);
            let sample = HealthSample {
                checked: self.count(articles, |a| matches!(a, Answer::Found | Answer::Missing)),
                missing: self.count(articles, |a| a == Answer::Missing),
            };
            if sample.missing > 0 || awaited.is_empty() {
                return sample;
            }
            let patience = if awaited.iter().any(|id| client.is_doubted(id)) {
                DOUBTED_PATIENCE
            } else {
                PATIENCE
            };
            let left = patience.saturating_sub(since.elapsed());
            if left.is_zero() {
                return sample;
            }
            let few = awaited.len() <= self.covers(articles).div_ceil(STRAGGLERS);
            let quiet = tokio::time::timeout(left.min(QUIET), answered)
                .await
                .is_err();
            if quiet
                && few
                && !self
                    .awaited(articles)
                    .iter()
                    .any(|id| client.is_doubted(id))
            {
                return sample;
            }
        }
    }

    fn awaited(&self, articles: &HashSet<&str>) -> Vec<String> {
        self.lock()
            .iter()
            .filter(|(id, answer)| **answer == Answer::Awaited && articles.contains(id.as_str()))
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn count(&self, articles: &HashSet<&str>, wanted: impl Fn(Answer) -> bool) -> usize {
        self.lock()
            .iter()
            .filter(|(id, answer)| wanted(**answer) && articles.contains(id.as_str()))
            .count()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Answer>> {
        self.answers.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The import reads both ends of every file itself.
fn unread<T>(segments: &[T]) -> &[T] {
    segments
        .get(1..segments.len().saturating_sub(1))
        .unwrap_or_default()
}

async fn ask(client: &Arc<Client>, id: &str, workload: Workload) -> Answer {
    for attempt in 1..=ATTEMPTS {
        match client.provider_stat(id, workload, None).await {
            Ok(()) => return Answer::Found,
            Err(Error::NotFound) => return Answer::Missing,
            Err(_) if attempt < ATTEMPTS => tokio::time::sleep(BACKOFF).await,
            Err(_) => {}
        }
    }
    Answer::Unknown
}

/// Evenly over `len`, both ends included.
pub fn spread(len: usize, wanted: usize) -> impl Iterator<Item = usize> {
    let wanted = wanted.clamp(len.min(2), len);
    (0..wanted).map(move |i| match wanted {
        1 => 0,
        _ => i * (len - 1) / (wanted - 1),
    })
}
