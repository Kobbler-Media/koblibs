#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use kob_usenet::vendor::nntp::{
    BodyExpectation, Client, Downloads, Endpoint, Lane, Pool, PoolConfig, Provider, TlsMode,
    Workload,
};
use kob_usenet::vendor::testkit::{Corpus, Impairment, LoopbackServer};
use tokio::task::JoinSet;

/// Bodies two jobs keeping `windows` requests each in flight get in the measured time.
async fn served(windows: [usize; 2]) -> [usize; 2] {
    let corpus = Corpus::generate(1025, 64, 16 * 1024);
    let server = LoopbackServer::start_impaired(
        corpus.articles.clone(),
        Impairment {
            response_delay: Duration::from_millis(40),
            ..Impairment::default()
        },
    )
    .await
    .unwrap();
    let endpoint = Endpoint::new(
        "127.0.0.1",
        server.addr().port(),
        TlsMode::Plain,
        None,
        Duration::from_secs(10),
    )
    .unwrap();
    let config = PoolConfig {
        max_connections: 18,
        pipeline_depth: 4,
        idle_timeout: Duration::from_secs(30),
        min_connections: 0,
    };
    let client = Arc::new(Client::new([Provider {
        pool: Pool::new(endpoint, config, Downloads::new(1000)).unwrap(),
        key: String::new(),
        name: String::new(),
        priority: 0,
        backbone: None,
    }]));
    let counts = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
    let mut tasks = JoinSet::new();
    for (window, count) in windows.into_iter().zip(&counts) {
        let lane = Lane::default();
        for worker in 0..window {
            let (client, count) = (Arc::clone(&client), Arc::clone(count));
            let ids: Vec<String> = corpus
                .articles
                .iter()
                .map(|a| a.message_id.clone())
                .collect();
            tasks.spawn(async move {
                for i in worker..=usize::MAX {
                    client
                        .body_in_lane(
                            &ids[i % ids.len()],
                            lane,
                            Workload::Queue,
                            None,
                            None,
                            BodyExpectation::NONE,
                        )
                        .await
                        .unwrap();
                    count.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        // The first job fills the pool before the second one starts.
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let read = || [0, 1].map(|job| counts[job].load(Ordering::Relaxed));
    let before = read();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let after = read();
    [after[0] - before[0], after[1] - before[1]]
}

#[tokio::test]
async fn a_job_starting_beside_a_full_one_gets_its_share_of_connections() {
    // The second case is a job near its end, with little left to ask for.
    for (windows, most) in [([96, 96], 2), ([200, 20], 4)] {
        let [first, second] = served(windows).await;
        assert!(second * most >= first, "{windows:?}: {first} and {second}");
    }
}
