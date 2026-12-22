#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kob_usenet::vendor::nntp::{
    Client, Downloads, Endpoint, Error, Pool, PoolConfig, Provider, TlsMode, Workload,
};
use kob_usenet::vendor::testkit::{Article, Corpus, Impairment, LoopbackServer};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::sleep;

const ARTICLE: usize = 16 * 1024;
const TICKS_PER_SECOND: usize = 4;
const KEPT: usize = 4;

fn corpus() -> Corpus {
    Corpus::generate(93, 32, ARTICLE)
}

fn endpoint(port: u16, tls: TlsMode) -> Endpoint {
    Endpoint::new("127.0.0.1", port, tls, None, Duration::from_secs(5)).unwrap()
}

fn provider(endpoint: Endpoint, connections: usize, depth: usize, priority: u32) -> Provider {
    let config = PoolConfig {
        max_connections: connections,
        pipeline_depth: depth,
        idle_timeout: Duration::from_secs(60),
        min_connections: 0,
    };
    Provider {
        pool: Pool::new(endpoint, config, Downloads::new(connections * depth)).unwrap(),
        key: format!("p{priority}"),
        name: format!("p{priority}"),
        priority,
        backbone: None,
    }
}

fn client_on(server: &LoopbackServer, connections: usize) -> Arc<Client> {
    let endpoint = endpoint(server.addr().port(), TlsMode::Plain);
    Arc::new(Client::new([provider(endpoint, connections, 4, 0)]))
}

fn read(client: &Arc<Client>, id: &str, workload: Workload) -> JoinHandle<Result<(), Error>> {
    let (client, id) = (Arc::clone(client), id.to_owned());
    tokio::spawn(async move { client.body(&id, workload, None).await.map(drop) })
}

/// Bodies moved at once, so that many connections are warm and idle.
async fn warm(client: &Arc<Client>, articles: &[Article]) {
    let reads: Vec<_> = articles
        .iter()
        .map(|a| read(client, &a.message_id, Workload::Stream))
        .collect();
    for read in reads {
        read.await.unwrap().unwrap();
    }
}

async fn stats_over(server: &LoopbackServer, span: Duration) -> usize {
    let before = server.stat_commands();
    sleep(span).await;
    server.stat_commands() - before
}

#[tokio::test]
async fn a_viewer_has_a_few_connections_kept_warm_whatever_the_round_trip() {
    let corpus = corpus();
    let server = LoopbackServer::start_impaired(
        corpus.articles.clone(),
        Impairment {
            response_delay: Duration::from_millis(150),
            ..Impairment::default()
        },
    )
    .await
    .unwrap();
    let client = client_on(&server, 16);
    warm(&client, &corpus.articles[..8]).await;
    let open = server.open_connections();
    sleep(Duration::from_millis(300)).await;
    let sent = stats_over(&server, Duration::from_secs(1)).await;
    let wanted = KEPT * TICKS_PER_SECOND;
    assert!(
        (wanted - 4..=wanted + 4).contains(&sent),
        "{sent} STATs in a second"
    );
    assert_eq!(server.open_connections(), open, "it opens nothing");
}

#[tokio::test]
async fn a_seek_beside_keep_warm_is_answered_correctly_and_promptly() {
    let corpus = corpus();
    let delay = Duration::from_millis(40);
    let server = LoopbackServer::start_impaired(
        corpus.articles.clone(),
        Impairment {
            response_delay: delay,
            ..Impairment::default()
        },
    )
    .await
    .unwrap();
    let client = client_on(&server, 16);
    warm(&client, &corpus.articles[..4]).await;
    for round in 0..12 {
        sleep(Duration::from_millis(283)).await;
        let started = Instant::now();
        let body = client
            .body(
                &corpus.articles[5 + round].message_id,
                Workload::Stream,
                None,
            )
            .await
            .unwrap();
        assert_eq!(body.data.len(), ARTICLE);
        assert!(started.elapsed() < delay * 4, "{:?}", started.elapsed());
    }
}

/// A download with twice the pool's requests in hand, until the set is dropped.
fn download(client: &Arc<Client>, articles: &[Article], requests: usize) -> JoinSet<()> {
    let ids: Arc<Vec<String>> = Arc::new(articles.iter().map(|a| a.message_id.clone()).collect());
    let mut tasks = JoinSet::new();
    for worker in 0..requests {
        let (client, ids) = (Arc::clone(client), Arc::clone(&ids));
        tasks.spawn(async move {
            for at in worker..=usize::MAX {
                let id = &ids[at % ids.len()];
                client.body(id, Workload::Queue, None).await.unwrap();
            }
        });
    }
    tasks
}

/// A viewer who starts beside a download gets a connection that is already moving data.
#[tokio::test]
async fn a_download_keeps_its_one_spare_connection_warm() {
    let corpus = corpus();
    let server = LoopbackServer::start_impaired(
        corpus.articles.clone(),
        Impairment {
            response_delay: Duration::from_millis(50),
            ..Impairment::default()
        },
    )
    .await
    .unwrap();
    let client = client_on(&server, 16);
    client.prewarm(16).await;
    // Every connection has gone cold.
    sleep(Duration::from_millis(1200)).await;
    let _tasks = download(&client, &corpus.articles, 16 * 8);
    sleep(Duration::from_secs(1)).await;
    for _ in 0..20 {
        let stats = client.stats().remove(0);
        let idle: Vec<_> = stats
            .connections
            .iter()
            .filter(|c| c.requests == 0)
            .map(|c| c.since_byte)
            .collect();
        assert!(
            idle.iter()
                .any(|age| age.is_some_and(|age| age < Duration::from_millis(500))),
            "{idle:?}"
        );
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_download_leaves_a_viewer_connections_and_takes_them_back() {
    const CONNECTIONS: usize = 16;
    let corpus = corpus();
    let server = LoopbackServer::start_impaired(
        corpus.articles.clone(),
        Impairment {
            response_delay: Duration::from_millis(50),
            ..Impairment::default()
        },
    )
    .await
    .unwrap();
    let client = client_on(&server, CONNECTIONS);
    let _tasks = download(&client, &corpus.articles, CONNECTIONS * 8);
    let idle = || {
        let stats = client.stats().remove(0);
        stats.connections.iter().filter(|c| c.requests == 0).count()
    };
    let mostly = async |least: usize, most: usize| {
        let mut held = 0;
        for _ in 0..50 {
            held += usize::from((least..=most).contains(&idle()));
            sleep(Duration::from_millis(5)).await;
        }
        held >= 40
    };
    sleep(Duration::from_millis(500)).await;
    assert!(
        mostly(0, 1).await,
        "a download alone uses the pool: {}",
        idle()
    );

    let id = &corpus.articles[0].message_id;
    client.body(id, Workload::Stream, None).await.unwrap();
    sleep(Duration::from_millis(500)).await;
    assert!(
        mostly(KEPT, KEPT + 1).await,
        "a viewer's spares: {}",
        idle()
    );

    sleep(Duration::from_secs(10)).await;
    assert!(mostly(0, 1).await, "the viewer has left: {}", idle());
}
