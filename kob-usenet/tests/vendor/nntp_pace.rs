#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

//! Providers on one level share the work by how fast they answer.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kob_usenet::vendor::nntp::{
    Client, Downloads, Endpoint, Pool, PoolConfig, Provider, TlsMode, Workload,
};
use kob_usenet::vendor::testkit::{Corpus, LoopbackServer, Refusal};
use tokio::task::JoinSet;

const SIZE: usize = 10_000;
const CONNECTIONS: usize = 4;
const STALL: Duration = Duration::from_secs(20);

fn provider(server: &LoopbackServer, key: &str) -> Provider {
    let endpoint = Endpoint::new(
        "127.0.0.1",
        server.addr().port(),
        TlsMode::Plain,
        None,
        Duration::from_secs(10),
    )
    .unwrap();
    let config = PoolConfig {
        max_connections: CONNECTIONS,
        pipeline_depth: 1,
        idle_timeout: Duration::from_secs(30),
        min_connections: 0,
    };
    Provider {
        pool: Pool::new(endpoint, config, Downloads::new(16)).unwrap(),
        key: key.to_owned(),
        name: key.to_owned(),
        priority: 0,
        backbone: None,
    }
}

async fn slowed(corpus: &Corpus, delay: Duration) -> LoopbackServer {
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    for article in &corpus.articles {
        server.stall_article(&article.message_id, usize::MAX, delay);
    }
    server
}

/// Reads every article, `lanes` at a time.
async fn read(client: &Arc<Client>, corpus: &Arc<Corpus>, workload: Workload, lanes: usize) {
    let mut running = JoinSet::new();
    for lane in 0..lanes {
        let (client, corpus) = (Arc::clone(client), Arc::clone(corpus));
        running.spawn(async move {
            for article in corpus.articles.iter().skip(lane).step_by(lanes) {
                let id = &article.message_id;
                client.body(id, workload, None).await.unwrap();
            }
        });
    }
    while let Some(lane) = running.join_next().await {
        lane.unwrap();
    }
}

#[tokio::test]
async fn the_faster_provider_serves_most_articles() {
    for workload in [Workload::Stream, Workload::Queue] {
        let corpus = Arc::new(Corpus::generate(1025, 60, SIZE));
        let slow = slowed(&corpus, Duration::from_millis(400)).await;
        let fast = slowed(&corpus, Duration::from_millis(20)).await;
        let client =
            Arc::new(Client::new([provider(&slow, "slow"), provider(&fast, "fast")]).with_pace());
        read(&client, &corpus, workload, 2).await;
        assert!(slow.body_commands() >= 1, "{workload:?}: never measured");
        assert!(
            slow.body_commands() <= 10,
            "{workload:?}: {} went to the slow provider",
            slow.body_commands()
        );
    }
}

#[tokio::test]
async fn a_stalled_provider_stops_getting_work_before_its_requests_time_out() {
    for workload in [Workload::Stream, Workload::Queue] {
        let corpus = Arc::new(Corpus::generate(1025, 200, SIZE));
        let stalled = slowed(&corpus, STALL).await;
        let healthy = slowed(&corpus, Duration::from_millis(100)).await;
        let client = Arc::new(
            Client::new([provider(&stalled, "stalled"), provider(&healthy, "healthy")]).with_pace(),
        );
        // More lanes than the healthy provider has connections, so there is overflow.
        let lanes = 3 * CONNECTIONS;
        let started = Instant::now();
        let _ = tokio::time::timeout(
            Duration::from_secs(8),
            read(&client, &corpus, workload, lanes),
        )
        .await;
        assert!(
            stalled.body_commands() <= CONNECTIONS + 2,
            "{workload:?}: {} went to the stalled provider",
            stalled.body_commands()
        );
        assert!(
            healthy.body_commands() >= 100,
            "{workload:?}: {} in {:?}",
            healthy.body_commands(),
            started.elapsed()
        );
    }
}

#[tokio::test]
async fn a_provider_that_lacks_everything_is_asked_last() {
    let corpus = Arc::new(Corpus::generate(1025, 60, SIZE));
    let empty = LoopbackServer::start(Vec::new()).await.unwrap();
    let full = slowed(&corpus, Duration::from_millis(60)).await;
    let client =
        Arc::new(Client::new([provider(&empty, "empty"), provider(&full, "full")]).with_pace());
    read(&client, &corpus, Workload::Queue, 2).await;
    assert!(empty.body_commands() <= 20, "{}", empty.body_commands());
}

#[tokio::test]
async fn an_article_stuck_on_a_silent_provider_is_asked_of_a_quick_one() {
    for workload in Workload::ALL {
        let corpus = Corpus::generate(1025, 1, SIZE);
        let stalled = slowed(&corpus, STALL).await;
        let quick = slowed(&corpus, Duration::from_millis(20)).await;
        let client =
            Client::new([provider(&stalled, "stalled"), provider(&quick, "quick")]).with_pace();
        let id = &corpus.articles[0].message_id;
        let started = Instant::now();
        let body = client.body(id, workload, None).await.unwrap();
        assert_eq!(body.data, corpus.data);
        let took = started.elapsed();
        assert!(took < Duration::from_secs(3), "{workload:?}: {took:?}");
        assert_eq!(quick.body_commands(), 1, "{workload:?}");
    }
}

#[tokio::test]
async fn a_lone_slow_provider_is_asked_once() {
    let corpus = Corpus::generate(1025, 1, SIZE);
    let slow = slowed(&corpus, Duration::from_secs(3)).await;
    let client = Client::new([provider(&slow, "slow")]).with_pace();
    let id = &corpus.articles[0].message_id;
    client.body(id, Workload::Queue, None).await.unwrap();
    assert_eq!(slow.body_commands(), 1);
}

#[tokio::test]
async fn an_availability_check_stuck_on_a_silent_provider_is_soon_asked_of_a_quick_one() {
    for workload in [Workload::Queue, Workload::Health, Workload::Stream] {
        let corpus = Corpus::generate(1025, 1, SIZE);
        let id = &corpus.articles[0].message_id;
        let silent = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let (_arrived, _release) = silent.hold_stat(id);
        let quick = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let client =
            Client::new([provider(&silent, "silent"), provider(&quick, "quick")]).with_pace();
        let started = Instant::now();
        client.stat(id, workload, None).await.unwrap();
        let took = started.elapsed();
        assert!(took < Duration::from_millis(900), "{workload:?}: {took:?}");
    }
}

#[tokio::test]
async fn a_request_waiting_for_a_login_that_never_ends_is_asked_of_a_quick_one() {
    let corpus = Corpus::generate(1025, 1, SIZE);
    let id = &corpus.articles[0].message_id;
    let hung =
        LoopbackServer::start_hanging(corpus.articles.clone(), 0, usize::MAX, Duration::ZERO)
            .await
            .unwrap();
    let quick = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let client = Client::new([provider(&hung, "hung"), provider(&quick, "quick")]).with_pace();
    let started = Instant::now();
    client.body(id, Workload::Queue, None).await.unwrap();
    let took = started.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[tokio::test]
async fn an_article_only_a_full_account_may_hold_waits_for_a_free_connection() {
    let corpus = Corpus::generate(1025, 1, SIZE);
    let id = &corpus.articles[0].message_id;
    let empty = LoopbackServer::start(Vec::new()).await.unwrap();
    let full = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    full.limit_slots(0, Refusal::default());
    let client = Client::new([provider(&empty, "empty"), provider(&full, "full")])
        .with_strict_levels()
        .with_pace();
    let (body, ()) = tokio::join!(client.body(id, Workload::Queue, None), async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        full.limit_slots(CONNECTIONS, Refusal::default());
    });
    assert_eq!(body.unwrap().data, corpus.data);
}
