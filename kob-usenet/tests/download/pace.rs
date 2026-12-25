use std::time::{Duration, Instant};

use kob_usenet::ServerConfig;
use kob_usenet::vendor::testkit::LoopbackServer;

use crate::post::{ARTICLE, Posted, video};
use crate::support::{Rig, assert_file, completed, run_job};

const ARTICLES: usize = 160;
const STALL: Duration = Duration::from_secs(20);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_moves_off_a_server_that_stops_answering() {
    let post = Posted::new("p", "Show.S01E01.mkv", video(ARTICLES * ARTICLE, 7));
    let rig = Rig::new(post.articles.clone()).await;
    let quick = LoopbackServer::start(post.articles.clone()).await.unwrap();
    for article in &post.articles {
        rig.nntp
            .stall_article(&article.message_id, usize::MAX, STALL);
        quick.stall_article(&article.message_id, usize::MAX, Duration::from_millis(60));
    }
    let engine = rig
        .engine_with(|c| {
            let first = c.servers[0].clone();
            c.servers.push(ServerConfig {
                id: "b".into(),
                name: "server b".into(),
                port: quick.addr().port(),
                ..first
            });
        })
        .await;
    let started = Instant::now();
    let dir = completed(&run_job(&rig, &engine, "Show.S01E01", &[&post]).await);
    assert_file(&dir, "Show.S01E01.mkv", &post.data);
    let (asked, took) = (rig.nntp.body_commands(), started.elapsed());
    assert!(asked <= 20, "{asked} articles went to the stalled server");
    assert!(took < STALL / 2, "{took:?}");
}
