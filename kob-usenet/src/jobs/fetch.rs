use std::sync::Arc;
use std::time::Duration;

use crate::vendor::nntp::{Body, Client, Error, Expect, Workload};

pub const MESSAGE_ID: &str = "message-id";
const ATTEMPTS: u32 = 4;
const BACKOFF: Duration = Duration::from_millis(500);
const PLANNING_LEAST: usize = 16;
const PLANNING_MOST: usize = 64;

#[derive(Clone)]
pub struct Fetcher {
    pub client: Arc<Client>,
}

pub enum Outcome {
    Body(Body),
    Missing,
    Corrupt,
}

pub enum First {
    Listed(Body),
    // Part 1 of a post counting its parts differently from the NZB: this file's, or another
    // file's under the id (#1915). The caller must prove which from the content.
    Unproven(Body),
    Missing,
    Corrupt,
}

pub fn classify(result: Result<Body, Error>) -> Result<Outcome, Error> {
    match result {
        Ok(body) => Ok(Outcome::Body(body)),
        Err(Error::NotFound) => Ok(Outcome::Missing),
        Err(
            Error::CrcMismatch { .. }
            | Error::Yenc(_)
            | Error::Placement(_)
            | Error::TooLarge
            | Error::InvalidArgument(MESSAGE_ID),
        ) => Ok(Outcome::Corrupt),
        Err(error) => Err(error),
    }
}

impl Fetcher {
    pub fn new(client: &Arc<Client>) -> Self {
        Self {
            client: Arc::clone(client),
        }
    }

    pub fn planning_breadth(&self) -> usize {
        self.client
            .max_connections()
            .clamp(PLANNING_LEAST, PLANNING_MOST)
    }

    pub async fn once(&self, id: &str, expect: Option<Expect>) -> Result<Outcome, Error> {
        classify(
            self.client
                .provider_body_with(id, Workload::Queue, None, None, expect)
                .await,
        )
    }

    pub async fn body(&self, id: &str) -> Result<Outcome, Error> {
        retry(|| self.once(id, None)).await
    }

    pub async fn first(&self, id: &str, parts: Option<u32>) -> Result<First, Error> {
        let any = Expect::at(0);
        let listed = parts.map_or(any, |parts| any.of_parts(parts));
        match retry(|| self.once(id, Some(listed))).await? {
            Outcome::Body(body) => Ok(First::Listed(body)),
            Outcome::Missing => Ok(First::Missing),
            Outcome::Corrupt => Ok(match retry(|| self.once(id, Some(any))).await? {
                Outcome::Body(body) => First::Unproven(body),
                Outcome::Missing => First::Missing,
                Outcome::Corrupt => First::Corrupt,
            }),
        }
    }

    pub async fn stat(&self, id: &str) -> Result<bool, Error> {
        retry(|| async {
            match self.client.provider_stat(id, Workload::Queue, None).await {
                Ok(()) => Ok(true),
                Err(Error::NotFound | Error::InvalidArgument(MESSAGE_ID)) => Ok(false),
                Err(error) => Err(error),
            }
        })
        .await
    }
}

async fn retry<T, F: Future<Output = Result<T, Error>>>(
    mut attempt: impl FnMut() -> F,
) -> Result<T, Error> {
    let mut tries = 1;
    loop {
        match attempt().await {
            Err(error) if tries < ATTEMPTS => {
                tracing::debug!(%error, tries, "retrying an article request");
                tokio::time::sleep(BACKOFF * tries).await;
                tries += 1;
            }
            result => return result,
        }
    }
}
