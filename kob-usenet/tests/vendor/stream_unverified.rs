#![allow(clippy::unwrap_used)] // Test helpers outside `#[test]` fns; panics are the assertions.

use std::io::SeekFrom;
use std::sync::Arc;
use std::time::Duration;

use kob_usenet::vendor::nntp::{
    BodyExpectation, Client, Downloads, Endpoint, Expect, Pool, PoolConfig, Provider, TlsMode,
    Workload,
};
use kob_usenet::vendor::stream::{Layout, Segment, SegmentReader};
use kob_usenet::vendor::testkit::{Corpus, LoopbackServer};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const SIZE: usize = 2 << 20;

#[tokio::test]
async fn only_playback_reads_a_large_article_before_it_is_verified() {
    let corpus = Corpus::generate(1025, 3, SIZE);
    let target = &corpus.articles[1];
    for workload in Workload::ALL {
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let (_, release) = server.hold_article_after(&target.message_id, target.wire.len() / 2);
        let mut reader = SegmentReader::new(client(&server), measured(&corpus), 2)
            .with_workload(workload)
            .strict(true);
        reader.seek(SeekFrom::Start(SIZE as u64)).await.unwrap();

        let mut head = vec![0; 64 * 1024];
        let early = tokio::time::timeout(
            Duration::from_millis(if workload == Workload::Stream {
                3000
            } else {
                400
            }),
            reader.read_exact(&mut head),
        )
        .await;
        assert_eq!(early.is_ok(), workload == Workload::Stream, "{workload:?}");
        release.send(()).unwrap();
        if early.is_err() {
            reader.read_exact(&mut head).await.unwrap();
        }
        assert_eq!(head, corpus.data[SIZE..SIZE + head.len()], "{workload:?}");
    }
}

#[tokio::test]
async fn a_streamed_article_keeps_its_last_byte_and_the_range_end_until_verified() {
    let corpus = Corpus::generate(1025, 3, SIZE);
    let target = &corpus.articles[1];
    let range_end = SIZE + SIZE / 2;
    for (end, held, chunked) in [
        (corpus.data.len(), 2 * SIZE - 1, false),
        (range_end, range_end - 1, false),
        (corpus.data.len(), 2 * SIZE - 1, true),
        (range_end, range_end - 1, true),
    ] {
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let (_, release) = server.hold_article_after(&target.message_id, target.wire.len() - 40);
        let mut reader = SegmentReader::new(client(&server), measured(&corpus), 2)
            .with_workload(Workload::Stream)
            .strict(true);
        reader.set_end(end as u64);
        reader.seek(SeekFrom::Start(SIZE as u64)).await.unwrap();

        let got = take(&mut reader, held - SIZE, chunked).await;
        assert_eq!(got, corpus.data[SIZE..held]);
        let last =
            tokio::time::timeout(Duration::from_millis(400), take(&mut reader, 1, chunked)).await;
        assert!(
            last.is_err(),
            "the byte before {end} waits for the CRC, chunked={chunked}"
        );
        release.send(()).unwrap();
        assert_eq!(take(&mut reader, 1, chunked).await, [corpus.data[held]]);
    }
}

#[tokio::test]
async fn a_copy_whose_headers_name_another_file_never_streams_and_fails() {
    let corpus = Corpus::generate(1025, 3, SIZE);
    let target = &corpus.articles[1];
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (_, release) = server.hold_article_after(&target.message_id, target.wire.len() / 2);
    let mut reader = SegmentReader::new(client(&server), named(&corpus, Some(0xDEAD_BEEF)), 2)
        .with_workload(Workload::Stream)
        .strict(true);
    reader.seek(SeekFrom::Start(SIZE as u64)).await.unwrap();

    let mut head = vec![0; 64 * 1024];
    let early =
        tokio::time::timeout(Duration::from_millis(400), reader.read_exact(&mut head)).await;
    assert!(early.is_err(), "no byte of the copy streams");
    release.send(()).unwrap();
    let read = reader.read_exact(&mut head).await;
    assert!(
        read.is_err(),
        "the only provider's copy is refused: {read:?}"
    );
}

#[tokio::test]
async fn a_copy_that_fails_after_streaming_stops_its_article_streaming() {
    let corpus = Corpus::generate(1025, 3, SIZE);
    let mut articles = corpus.articles.clone();
    let id = articles[1].message_id.clone();
    // One data byte changed in the middle: the lines keep their structure, the CRC fails.
    let wire = &mut articles[1].wire;
    let at = wire.len() / 2
        + wire[wire.len() / 2..]
            .iter()
            .position(u8::is_ascii_alphabetic)
            .unwrap();
    wire[at] = if wire[at] == b'a' { b'b' } else { b'a' };
    for strict in [false, true] {
        let server = LoopbackServer::start(articles.clone()).await.unwrap();
        let client = client(&server);
        let mut reader = SegmentReader::new(Arc::clone(&client), measured(&corpus), 2)
            .with_workload(Workload::Stream)
            .strict(strict);
        reader.seek(SeekFrom::Start(SIZE as u64)).await.unwrap();
        let mut rest = vec![0; SIZE];
        let _ = reader.read_exact(&mut rest).await;
        assert_eq!(client.streams(&id), !strict, "strict={strict}");
    }
}

/// Reads `len` bytes through `poll_chunk` or `poll_read`.
async fn take(reader: &mut SegmentReader, len: usize, chunked: bool) -> Vec<u8> {
    let mut got = Vec::new();
    if chunked {
        while got.len() < len {
            let chunk = std::future::poll_fn(|cx| reader.poll_chunk(cx, len - got.len()))
                .await
                .unwrap()
                .unwrap();
            got.extend_from_slice(&chunk);
        }
    } else {
        got.resize(len, 0);
        reader.read_exact(&mut got).await.unwrap();
    }
    got
}

fn client(server: &LoopbackServer) -> Arc<Client> {
    // One connection: a hedge needs another, and would fetch the held article whole.
    let config = PoolConfig {
        max_connections: 1,
        pipeline_depth: 4,
        idle_timeout: Duration::from_secs(5),
        min_connections: 0,
    };
    let endpoint = Endpoint::new(
        "127.0.0.1",
        server.addr().port(),
        TlsMode::Plain,
        None,
        Duration::from_secs(5),
    )
    .unwrap();
    Arc::new(Client::new([Provider {
        pool: Pool::new(endpoint, config, Downloads::new(32)).unwrap(),
        key: "p0".to_owned(),
        name: String::new(),
        priority: 0,
        backbone: None,
    }]))
}

/// The corpus's layout with the geometry an import measures.
fn measured(corpus: &Corpus) -> Arc<Layout> {
    named(corpus, None)
}

/// [`measured`], expecting the posted file's `=ybegin name=` to have CRC `name_crc`.
fn named(corpus: &Corpus, name_crc: Option<u32>) -> Arc<Layout> {
    Arc::new(Layout::new(
        corpus
            .articles
            .iter()
            .enumerate()
            .map(|(i, a)| Segment {
                message_id: a.message_id.clone(),
                size: SIZE as u64,
                expect: Some(Expect::exact((i * SIZE) as u64, SIZE as u32)),
                trusted: true,
                expected: BodyExpectation {
                    file_size: Some(corpus.data.len() as u64),
                    name_crc,
                    ..BodyExpectation::NONE
                },
            })
            .collect(),
    ))
}
