use std::time::{Duration, Instant};

use kob_usenet::Purpose;
use kob_usenet::vendor::testkit::LoopbackServer;
use tokio::io::AsyncReadExt;

use crate::support::{Fixture, engine, import, output, server};

const STALL: Duration = Duration::from_secs(20);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_release_opens_and_plays_beside_a_server_that_stops_answering() {
    let fixture = Fixture::season();
    let name = "Show.S01E01.mkv";
    let stalled = LoopbackServer::start(fixture.articles()).await.unwrap();
    let quick = LoopbackServer::start(fixture.articles()).await.unwrap();
    for article in fixture.articles() {
        stalled.stall_article(&article.message_id, usize::MAX, STALL);
    }
    let dir = tempfile::tempdir().unwrap();
    let servers = vec![server("stalled", &stalled, 0), server("quick", &quick, 0)];
    let engine = engine(dir.path(), servers).await;
    let started = Instant::now();
    let release = import(&engine, &fixture.standard_nzb(), None).await;
    let mut all = Vec::new();
    engine
        .open(&release.key, output(&release, name), Purpose::Play)
        .unwrap()
        .read_to_end(&mut all)
        .await
        .unwrap();
    assert!(all == fixture.data(name));
    let took = started.elapsed();
    assert!(took < STALL / 3, "{took:?}");
}
