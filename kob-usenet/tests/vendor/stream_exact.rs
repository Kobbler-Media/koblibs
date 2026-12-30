#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

//! Exact reads fail on a damaged file like analysis reads, but are fetched like playback.

use std::io::SeekFrom;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kob_usenet::vendor::nntp::{
    Client, Downloads, Endpoint, Expect, Pool, PoolConfig, Provider, TlsMode, Workload,
};
use kob_usenet::vendor::stream::{Budget, Layout, Rank, Segment, SegmentReader};
use kob_usenet::vendor::testkit::{Corpus, Impairment, LoopbackServer};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const SIZE: usize = 64 * 1024;
/// Far above every limit under test, so waiting it out shows as a failure.
const TIMEOUT: Duration = Duration::from_secs(15);

fn provider(server: &LoopbackServer, connections: usize) -> Provider {
    let endpoint = Endpoint::new(
        "127.0.0.1",
        server.addr().port(),
        TlsMode::Plain,
        None,
        TIMEOUT,
    )
    .unwrap();
    let config = PoolConfig {
        max_connections: connections,
        pipeline_depth: 1,
        idle_timeout: Duration::from_secs(30),
        min_connections: 0,
    };
    Provider {
        pool: Pool::new(endpoint, config, Downloads::new(32)).unwrap(),
        key: server.addr().to_string(),
        name: String::new(),
        priority: 0,
        backbone: None,
    }
}

fn client(server: &LoopbackServer, connections: usize) -> Arc<Client> {
    Arc::new(Client::new([provider(server, connections)]))
}

fn reader(client: &Arc<Client>, corpus: &Corpus, rank: Rank) -> SegmentReader {
    streaming(client, corpus, rank).with_whole_articles()
}

fn streaming(client: &Arc<Client>, corpus: &Corpus, rank: Rank) -> SegmentReader {
    windowed(client, corpus, rank, 6)
}

fn windowed(client: &Arc<Client>, corpus: &Corpus, rank: Rank, prefetch: usize) -> SegmentReader {
    let size = u32::try_from(SIZE).unwrap();
    let segments = corpus
        .articles
        .iter()
        .enumerate()
        .map(|(i, article)| Segment {
            message_id: article.message_id.clone(),
            size: SIZE as u64,
            expect: Some(Expect::exact((i * SIZE) as u64, size)),
            trusted: true,
        })
        .collect();
    SegmentReader::new(
        Arc::clone(client),
        Arc::new(Layout::new(segments)),
        prefetch,
    )
    .with_exact(rank)
}

#[tokio::test]
async fn a_missing_article_fails_the_read_after_the_bytes_before_it() {
    let corpus = Corpus::generate(1025, 3, SIZE);
    let server = LoopbackServer::start(corpus.articles[..2].to_vec())
        .await
        .unwrap();
    for rank in [Rank::Playback, Rank::Ahead] {
        let mut read = Vec::new();
        let mut reader = reader(&client(&server, 4), &corpus, rank);
        assert!(reader.read_to_end(&mut read).await.is_err(), "{rank:?}");
        assert_eq!(read, corpus.data[..2 * SIZE], "{rank:?}");
    }
}

#[tokio::test]
async fn exact_reads_are_playback_and_race_a_silent_connection() {
    let corpus = Corpus::generate(1025, 6, SIZE);
    for rank in [Rank::Playback, Rank::Ahead] {
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        server.stall_article(&corpus.articles[1].message_id, 1, TIMEOUT);
        let client = client(&server, 8);
        let started = Instant::now();
        let mut all = Vec::new();
        reader(&client, &corpus, rank)
            .read_to_end(&mut all)
            .await
            .unwrap();
        assert_eq!(all, corpus.data, "{rank:?}");
        assert!(started.elapsed() < TIMEOUT / 3, "{rank:?}");
        let stats = &client.stats()[0];
        assert_eq!(stats.workloads[Workload::Health as usize].bytes, 0);
        assert!(stats.workloads[Workload::Stream as usize].bytes >= corpus.data.len() as u64);
    }
}

#[tokio::test]
async fn playback_goes_before_a_read_ahead_of_it() {
    let corpus = Corpus::generate(1025, 12, SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let client = client(&server, 1);
    let (_, held) = server.hold_article(&corpus.articles[0].message_id);
    let ahead = tokio::spawn({
        let mut reader = reader(&client, &corpus, Rank::Ahead);
        async move {
            reader
                .read_to_end(&mut Vec::new())
                .await
                .map(|_| Instant::now())
        }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let playing = tokio::spawn({
        let id = corpus.articles[11].message_id.clone();
        let client = Arc::clone(&client);
        async move {
            client.body(&id, Workload::Stream, None).await.unwrap();
            Instant::now()
        }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(held);
    let (played, cached) = (playing.await.unwrap(), ahead.await.unwrap().unwrap());
    assert!(played < cached);
}

/// How long `ahead` takes beside a playback whose read-ahead fills the server for 6 seconds.
/// The first `stuck` articles of `ahead` are silent on the connection first asked.
async fn beside_a_long_read_ahead(connections: usize, stuck: usize) -> Duration {
    const DELAY: Duration = Duration::from_millis(200);
    let (played, ahead) = (
        Corpus::generate(1025, 30, SIZE),
        Corpus::generate(1026, 2, SIZE),
    );
    let articles = [played.articles.clone(), ahead.articles.clone()].concat();
    let impairment = Impairment {
        response_delay: DELAY,
        ..Impairment::default()
    };
    let server = LoopbackServer::start_impaired(articles, impairment)
        .await
        .unwrap();
    for article in &ahead.articles[..stuck] {
        server.stall_article(&article.message_id, 1, TIMEOUT);
    }
    let client = client(&server, connections);
    let mut cached = Vec::new();
    let mut playback = windowed(&client, &played, Rank::Playback, 30);
    let mut copy = reader(&client, &ahead, Rank::Ahead);
    let play = async {
        if stuck > 0 {
            tokio::time::sleep(DELAY).await;
        }
        playback.read_to_end(&mut Vec::new()).await.unwrap();
    };
    let copying = async {
        if stuck == 0 {
            tokio::time::sleep(DELAY).await;
        }
        let started = Instant::now();
        let mut head = vec![0; SIZE];
        copy.read_exact(&mut head).await.unwrap();
        cached.extend(head);
        started.elapsed()
    };
    let took = tokio::select! {
        took = copying => took,
        () = async { play.await; std::future::pending().await } => unreachable!(),
    };
    assert_eq!(cached, ahead.data[..SIZE]);
    took
}

#[tokio::test]
async fn a_copy_ahead_does_not_starve_behind_read_ahead() {
    assert!(beside_a_long_read_ahead(1, 0).await < Duration::from_secs(4));
}

#[tokio::test]
async fn a_silent_article_is_raced_though_read_ahead_leaves_no_connection_idle() {
    assert!(beside_a_long_read_ahead(3, 2).await < Duration::from_secs(4));
}

#[tokio::test]
async fn a_race_that_is_silent_too_moves_on_to_another_provider() {
    let corpus = Corpus::generate(1025, 1, SIZE);
    let mut servers = Vec::new();
    for silent in [true, true, false] {
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        if silent {
            server.stall_article(&corpus.articles[0].message_id, usize::MAX, TIMEOUT);
        }
        servers.push(server);
    }
    let client = Client::new(servers.iter().map(|server| provider(server, 4))).with_pace();
    let started = Instant::now();
    let mut read = Vec::new();
    reader(&Arc::new(client), &corpus, Rank::Playback)
        .read_to_end(&mut read)
        .await
        .unwrap();
    assert_eq!(read, corpus.data);
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn a_slow_provider_does_not_put_off_the_race_for_a_silent_article() {
    const DELAY: Duration = Duration::from_secs(2);
    let corpus = Corpus::generate(1025, 9, SIZE);
    let impairment = Impairment {
        response_delay: DELAY,
        ..Impairment::default()
    };
    let server = LoopbackServer::start_impaired(corpus.articles.clone(), impairment)
        .await
        .unwrap();
    server.stall_article(&corpus.articles[7].message_id, 1, TIMEOUT);
    let mut reader = reader(&client(&server, 16), &corpus, Rank::Playback);
    let mut before = vec![0; 7 * SIZE];
    reader.read_exact(&mut before).await.unwrap();
    let started = Instant::now();
    reader.read_exact(&mut vec![0; SIZE]).await.unwrap();
    assert!(started.elapsed() < DELAY * 13 / 8);
}

#[tokio::test]
async fn an_early_race_does_not_hold_up_the_next_one() {
    let corpus = Corpus::generate(1025, 10, SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    server.stall_article(&corpus.articles[6].message_id, 2, TIMEOUT);
    let client = client(&server, 8);
    let mut reader = reader(&client, &corpus, Rank::Playback).with_budget(Budget::new(64 * SIZE));
    let mut head = vec![0; 5 * SIZE + 1];
    reader.read_exact(&mut head).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1600)).await;
    reader.read_exact(&mut head[..1]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(server.stalled(&corpus.articles[6].message_id), 2);
    let started = Instant::now();
    reader.read_to_end(&mut Vec::new()).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn an_exact_read_streams_an_article_unless_it_must_be_whole() {
    let corpus = Corpus::generate(1025, 1, SIZE);
    for whole in [false, true] {
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let (_, held) = server.hold_trailer(&corpus.articles[0].message_id);
        let mut reader = streaming(&client(&server, 1), &corpus, Rank::Playback);
        if whole {
            reader = reader.with_whole_articles();
        }
        let mut head = vec![0; 1000];
        let early =
            tokio::time::timeout(Duration::from_millis(300), reader.read_exact(&mut head)).await;
        assert_eq!(early.is_err(), whole);
        drop(held);
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).await.unwrap();
        assert!(corpus.data.ends_with(&rest));
    }
}

#[tokio::test]
async fn an_exact_read_ends_in_an_error_when_a_streamed_copy_proves_corrupt() {
    let corpus = Corpus::generate(1025, 2, SIZE);
    let mut articles = corpus.articles.clone();
    let wire = &mut articles[0].wire;
    let trailer = wire.windows(6).rposition(|w| w == b"pcrc32").unwrap() + 7;
    wire[trailer] = if wire[trailer] == b'0' { b'1' } else { b'0' };
    let server = LoopbackServer::start(articles).await.unwrap();
    let (_, held) = server.hold_trailer(&corpus.articles[0].message_id);
    let mut reader = streaming(&client(&server, 1), &corpus, Rank::Playback);
    let mut head = vec![0; 1000];
    reader.read_exact(&mut head).await.unwrap();
    drop(held);
    let mut rest = Vec::new();
    assert!(reader.read_to_end(&mut rest).await.is_err());
    assert!(rest.len() < SIZE);
}

/// A provider sends slowly on a connection that has stood idle, so the articles right after
/// a seek need the warm ones as much as the first does.
#[tokio::test]
async fn playback_opens_on_the_warm_connections_and_what_is_far_ahead_leaves_some() {
    const KEPT: usize = 4;
    for (rank, articles, on_warm_only) in [
        (Rank::Playback, KEPT, true),
        (Rank::Playback, KEPT + 2, false),
        (Rank::Ahead, KEPT, false),
    ] {
        let corpus = Corpus::generate(1025, 8 + articles, SIZE);
        let server = LoopbackServer::start_impaired(
            corpus.articles.clone(),
            Impairment {
                response_delay: Duration::from_millis(50),
                ..Impairment::default()
            },
        )
        .await
        .unwrap();
        let client = client(&server, 16);
        let opening = corpus.articles[..8].iter().map(|article| {
            let (client, id) = (Arc::clone(&client), article.message_id.clone());
            tokio::spawn(async move { client.body(&id, Workload::Stream, None).await.map(drop) })
        });
        for opened in opening.collect::<Vec<_>>() {
            opened.await.unwrap().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let cold = || {
            let stats = client.stats().remove(0);
            let ages = stats.connections.iter().filter_map(|c| c.since_byte);
            ages.filter(|age| *age > Duration::from_secs(1)).count()
        };
        let before = cold();
        assert_eq!(before, 8 - KEPT);
        let mut reader = streaming(&client, &corpus, rank);
        reader
            .seek(SeekFrom::Start((8 * SIZE) as u64))
            .await
            .unwrap();
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, corpus.data[8 * SIZE..], "{rank:?}");
        assert_eq!(cold() == before, on_warm_only, "{rank:?} {articles}");
    }
}
