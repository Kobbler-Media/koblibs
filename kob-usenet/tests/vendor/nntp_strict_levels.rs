#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

//! With strict levels a lower level is spent only on articles the level above lacks.

use std::sync::Arc;
use std::time::Duration;

use kob_usenet::vendor::nntp::{
    Client, Downloads, Endpoint, Pool, PoolConfig, Provider, TlsMode, Workload,
};
use kob_usenet::vendor::testkit::{Corpus, LoopbackServer};

const SIZE: usize = 10_000;

fn provider(server: &LoopbackServer, priority: u32, downloads: &Arc<Downloads>) -> Provider {
    let endpoint = Endpoint::new(
        "127.0.0.1",
        server.addr().port(),
        TlsMode::Plain,
        None,
        Duration::from_millis(150),
    )
    .unwrap();
    let config = PoolConfig {
        max_connections: 2,
        pipeline_depth: 1,
        idle_timeout: Duration::from_secs(30),
        min_connections: 0,
    };
    Provider {
        pool: Pool::new(endpoint, config, Arc::clone(downloads)).unwrap(),
        key: priority.to_string(),
        name: priority.to_string(),
        priority,
        backbone: None,
    }
}

fn client<const N: usize>(servers: [(&LoopbackServer, u32); N]) -> Client {
    let downloads = Downloads::new(16);
    Client::new(servers.map(|(server, priority)| provider(server, priority, &downloads)))
        .with_strict_levels()
}

#[derive(Clone, Copy, Debug)]
enum Primary {
    Down,
    Silent,
    PeerDown,
}

#[tokio::test]
async fn a_level_that_did_not_miss_never_spends_the_next_one() {
    let corpus = Corpus::generate(1025, 2, SIZE);
    for scenario in [Primary::Down, Primary::Silent, Primary::PeerDown] {
        for workload in Workload::ALL {
            let first = match scenario {
                Primary::PeerDown => LoopbackServer::start(Vec::new()).await.unwrap(),
                _ => LoopbackServer::start(corpus.articles.clone())
                    .await
                    .unwrap(),
            };
            let peer = LoopbackServer::start(Vec::new()).await.unwrap();
            let backup = LoopbackServer::start(corpus.articles.clone())
                .await
                .unwrap();
            let client = match scenario {
                Primary::PeerDown => client([(&first, 0), (&peer, 0), (&backup, 1)]),
                _ => client([(&first, 0), (&backup, 1)]),
            };
            match scenario {
                Primary::Down => first.refuse().await,
                Primary::PeerDown => peer.refuse().await,
                Primary::Silent => {
                    for article in &corpus.articles {
                        first.stall_article(&article.message_id, 99, Duration::from_secs(2));
                    }
                }
            }
            // Repeated until the circuit opens, which skips the level instead of asking it.
            for i in 0..6 {
                let id = &corpus.articles[i % 2].message_id;
                let body = client.body(id, workload, None).await;
                assert!(body.is_err(), "{scenario:?} {workload:?}");
            }
            assert_eq!(backup.body_commands(), 0, "{scenario:?} {workload:?}");
        }
    }
}

#[tokio::test]
async fn an_article_every_provider_above_misses_comes_from_the_next_level() {
    let corpus = Corpus::generate(1025, 1, SIZE);
    let empty = LoopbackServer::start(Vec::new()).await.unwrap();
    let peer = LoopbackServer::start(Vec::new()).await.unwrap();
    let backup = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let client = client([(&empty, 0), (&peer, 0), (&backup, 1)]);
    let id = &corpus.articles[0].message_id;
    let body = client.body(id, Workload::Stream, None).await.unwrap();
    assert_eq!(body.data, corpus.data);
}

#[tokio::test]
async fn a_hedge_stays_on_the_first_level() {
    let corpus = Corpus::generate(1025, 1, SIZE);
    let empty = LoopbackServer::start(Vec::new()).await.unwrap();
    let backup = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let client = client([(&empty, 0), (&backup, 1)]);
    let id = &corpus.articles[0].message_id;
    assert!(client.hedge(id, None, None).await.is_err());
    assert_eq!(backup.body_commands(), 0);
}
