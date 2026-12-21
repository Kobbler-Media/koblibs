#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

//! What a reader does when the copy it waits on is damaged, silent or below the primary level.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kob_usenet::vendor::nntp::{
    BodyExpectation, Client, Downloads, Endpoint, Expect, Pool, PoolConfig, Provider, TlsMode,
    Workload,
};
use kob_usenet::vendor::stream::{Layout, Segment, SegmentReader};
use kob_usenet::vendor::testkit::{Corpus, LoopbackServer};
use tokio::io::AsyncReadExt;
use tokio::time::timeout;

/// Far above every limit under test, so waiting it out shows as a failure.
const TIMEOUT: Duration = Duration::from_secs(15);

fn provider(server: &LoopbackServer, downloads: &Arc<Downloads>, priority: u32) -> Provider {
    let endpoint = Endpoint::new(
        "127.0.0.1",
        server.addr().port(),
        TlsMode::Plain,
        None,
        TIMEOUT,
    )
    .unwrap();
    let config = PoolConfig {
        max_connections: 8,
        pipeline_depth: 4,
        idle_timeout: Duration::from_secs(30),
        min_connections: 0,
    };
    Provider {
        pool: Pool::new(endpoint, config, Arc::clone(downloads)).unwrap(),
        key: priority.to_string(),
        name: String::new(),
        priority,
        backbone: None,
    }
}

fn reader(client: Arc<Client>, corpus: &Corpus, size: usize, workload: Workload) -> SegmentReader {
    let segments = corpus
        .articles
        .iter()
        .enumerate()
        .map(|(i, article)| Segment {
            message_id: article.message_id.clone(),
            size: size as u64,
            expect: Some(Expect::exact(
                (i * size) as u64,
                u32::try_from(size).unwrap(),
            )),
            trusted: true,
            expected: BodyExpectation {
                file_size: Some(corpus.data.len() as u64),
                ..BodyExpectation::NONE
            },
        })
        .collect();
    SegmentReader::new(client, Arc::new(Layout::new(segments)), 6)
        .with_workload(workload)
        .strict(true)
}

#[tokio::test]
async fn a_streamed_copy_found_damaged_ends_the_read_without_waiting_for_its_rest() {
    const SIZE: usize = 2 << 20;
    let corpus = Corpus::generate(1025, 1, SIZE);
    let mut articles = corpus.articles.clone();
    let wire = &mut articles[0].wire;
    // Ten characters gone from one line a quarter in: its length is wrong.
    let quarter = wire.len() / 4;
    let line = quarter + wire[quarter..].iter().position(|&b| b == b'\n').unwrap() + 20;
    let cut = line
        + (0..60)
            .find(|i| !wire[line + i..line + i + 12].contains(&b'='))
            .unwrap();
    wire.drain(cut + 1..cut + 11);
    let held_at = wire.len() / 2;
    for chunked in [false, true] {
        let server = LoopbackServer::start(articles.clone()).await.unwrap();
        let _held = server.hold_article_after(&articles[0].message_id, held_at);
        let client = Arc::new(Client::new([provider(&server, &Downloads::new(8), 0)]));
        let mut reader = reader(client, &corpus, SIZE, Workload::Stream);
        let mut got = 0;
        let read = async {
            loop {
                let bytes = if chunked {
                    std::future::poll_fn(|cx| reader.poll_chunk(cx, 65536))
                        .await?
                        .unwrap()
                        .to_vec()
                } else {
                    let mut bytes = vec![0; 65536];
                    let n = reader.read(&mut bytes).await?;
                    bytes.truncate(n);
                    bytes
                };
                assert_eq!(bytes, corpus.data[got..got + bytes.len()]);
                got += bytes.len();
            }
        };
        let ended: Result<std::io::Result<()>, _> = timeout(Duration::from_secs(3), read).await;
        assert!(matches!(ended, Ok(Err(_))), "chunked={chunked}: {ended:?}");
    }
}

#[tokio::test]
async fn a_connection_silent_mid_body_is_raced_for_playback_and_cache_ahead() {
    const SIZE: usize = 64 * 1024;
    let corpus = Corpus::generate(1025, 6, SIZE);
    for workload in [Workload::Stream, Workload::Cache] {
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let _held = server.hold_article_after(&corpus.articles[1].message_id, 20_000);
        let client = Arc::new(Client::new([provider(&server, &Downloads::new(32), 0)]));
        let mut reader = reader(client, &corpus, SIZE, workload);
        let started = Instant::now();
        let mut all = Vec::new();
        reader.read_to_end(&mut all).await.unwrap();
        assert_eq!(all, corpus.data, "{workload:?}");
        assert!(
            started.elapsed() < TIMEOUT / 3,
            "{workload:?} waited {:?}",
            started.elapsed()
        );
    }
}

#[tokio::test]
async fn a_slow_backup_is_not_asked_again_for_the_article_it_is_sending() {
    const SIZE: usize = 64 * 1024;
    let corpus = Corpus::generate(1025, 1, SIZE);
    let primary = LoopbackServer::start(Vec::new()).await.unwrap();
    let backup = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    backup.stall_article(&corpus.articles[0].message_id, 1, Duration::from_secs(2));
    let downloads = Downloads::new(32);
    let client = Arc::new(Client::new([
        provider(&primary, &downloads, 0),
        provider(&backup, &downloads, 99),
    ]));
    let mut reader = reader(client, &corpus, SIZE, Workload::Stream);
    let mut all = Vec::new();
    reader.read_to_end(&mut all).await.unwrap();
    assert_eq!(all, corpus.data);
    assert_eq!(backup.body_commands(), 1);
}
