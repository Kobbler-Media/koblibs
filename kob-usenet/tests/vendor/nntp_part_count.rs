#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

//! One id can name the first part of different posts on different providers.

use std::time::Duration;

use kob_usenet::vendor::nntp::{
    Client, Downloads, Endpoint, Error, Expect, Pool, PoolConfig, Provider, TlsMode, Workload,
};
use kob_usenet::vendor::testkit::{Article, Corpus, LoopbackServer};

const SIZE: usize = 10_000;

async fn client(posts: [Vec<Article>; 2]) -> (Client, [LoopbackServer; 2]) {
    let [a, b] = posts;
    let servers = [
        LoopbackServer::start(a).await.unwrap(),
        LoopbackServer::start(b).await.unwrap(),
    ];
    let downloads = Downloads::new(8);
    let client = Client::new([0, 1].map(|i: usize| {
        let endpoint = Endpoint::new(
            "127.0.0.1",
            servers[i].addr().port(),
            TlsMode::Plain,
            None,
            Duration::from_secs(5),
        )
        .unwrap();
        let config = PoolConfig {
            max_connections: 1,
            pipeline_depth: 1,
            idle_timeout: Duration::from_secs(5),
            min_connections: 0,
        };
        Provider {
            pool: Pool::new(endpoint, config, downloads.clone()).unwrap(),
            key: i.to_string(),
            name: i.to_string(),
            priority: u32::try_from(i).unwrap(),
            backbone: None,
        }
    }));
    (client, servers)
}

#[tokio::test]
async fn a_first_part_of_a_post_with_another_part_count_fails_over() {
    let (wanted, other) = (Corpus::generate(1, 3, SIZE), Corpus::generate(2, 5, SIZE));
    let mut stray = other.articles[0].clone();
    stray.message_id.clone_from(&wanted.articles[0].message_id);
    let id = &wanted.articles[0].message_id;
    let expect = Expect::at(0).of_parts(3);

    let (both, _servers) = client([vec![stray.clone()], wanted.articles.clone()]).await;
    let body = both
        .body_with(id, Workload::Queue, None, None, Some(expect))
        .await
        .unwrap();
    assert!(body.data == wanted.data[..SIZE]);

    let (neither, _servers) = client([vec![stray.clone()], vec![stray]]).await;
    let body = |expect| neither.body_with(id, Workload::Queue, None, None, Some(expect));
    assert!(matches!(body(expect).await, Err(Error::Placement(_))));
    let kept = body(Expect::at(0)).await.unwrap();
    assert!(kept.data == other.data[..SIZE]);
    assert!(!expect.admits_body(&kept) && Expect::at(0).admits_body(&kept));
}
