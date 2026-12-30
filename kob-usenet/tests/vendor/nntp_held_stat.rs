#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

//! A check the provider is slow to answer.

use std::sync::Arc;
use std::time::Duration;

use kob_usenet::vendor::nntp::{
    Client, Downloads, Endpoint, Pool, PoolConfig, Provider, TlsMode, Workload,
};
use kob_usenet::vendor::testkit::{Corpus, LoopbackServer};
use tokio::task::JoinSet;

#[tokio::test]
async fn a_check_stuck_at_the_provider_holds_up_no_other() {
    let corpus = Corpus::generate(1, 13, 1_000);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let endpoint = Endpoint::new(
        "127.0.0.1",
        server.addr().port(),
        TlsMode::Plain,
        None,
        Duration::from_secs(5),
    )
    .unwrap();
    let config = PoolConfig {
        max_connections: 4,
        pipeline_depth: 2,
        idle_timeout: Duration::from_secs(5),
        min_connections: 0,
    };
    let client = Arc::new(Client::new([Provider {
        pool: Pool::new(endpoint, config, Downloads::new(8)).unwrap(),
        key: "a".into(),
        name: "a".into(),
        priority: 0,
        backbone: None,
    }]));
    client.prewarm(4).await;
    for _ in 0..20 {
        let _held = server.hold_stat(&corpus.articles[7].message_id);
        let mut checks = JoinSet::new();
        for article in &corpus.articles {
            let (client, id) = (Arc::clone(&client), article.message_id.clone());
            checks.spawn(async move { client.provider_stat(&id, Workload::Stream, None).await });
        }
        for _ in 1..corpus.articles.len() {
            tokio::time::timeout(Duration::from_secs(1), checks.join_next())
                .await
                .expect("only the held check waits")
                .unwrap()
                .unwrap()
                .unwrap();
        }
    }
}
