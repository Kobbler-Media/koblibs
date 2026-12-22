use std::time::Duration;

use crate::nzb;
use crate::post::{ARTICLE, Posted, video};
use crate::repair::Protected;
use crate::support::{Rig, assert_file, completed, finish};

const HELD: Duration = Duration::from_secs(5);

#[tokio::test]
async fn planning_starts_while_the_par2_index_is_still_on_its_way() {
    let release = Protected::new(
        vec![Posted::new(
            "e01",
            "Show.S01E01.mkv",
            video(12 * ARTICLE, 41),
        )],
        "Show",
        &[(0, 2)],
    );
    let posts = release.posts();
    let index = posts.iter().find(|p| p.name.ends_with(".par2")).unwrap();
    let rig = Rig::new(release.articles_without(&[])).await;
    let first = &release.files[0].articles[..1];
    rig.count_bodies(first);
    let (asked, held) = rig.nntp.hold_article(index.id(0));
    let engine = rig.engine().await;
    let spec = rig.spec("Show", nzb::of(&posts), None);
    let id = spec.id.clone();
    engine.add_job(spec).await.unwrap();

    asked.await.unwrap();
    tokio::time::timeout(HELD, async {
        while rig.bodies(first) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the video's first article is asked for while the index is held");
    drop(held);

    let dir = completed(&finish(&engine, &id).await);
    assert_file(&dir, "Show.S01E01.mkv", &release.files[0].data);
}

#[tokio::test]
async fn a_job_opens_every_connection_while_it_is_still_being_planned() {
    let video = Posted::new("e01", "Show.S01E01.mkv", video(12 * ARTICLE, 42));
    let rig = Rig::new(video.articles.clone()).await;
    let (asked, held) = rig.nntp.hold_article(video.id(0));
    let config = rig.config();
    let connections = config.servers[0].connections;
    let engine = rig.engine().await;
    let spec = rig.spec("Show", nzb::of(&[&video]), None);
    let id = spec.id.clone();
    engine.add_job(spec).await.unwrap();

    asked.await.unwrap();
    tokio::time::timeout(HELD, async {
        while rig.nntp.open_connections() < connections {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("every connection opens before the first article arrives");
    drop(held);
    completed(&finish(&engine, &id).await);
}

#[tokio::test]
async fn one_slow_check_does_not_hold_back_the_others() {
    let video = Posted::new("e01", "Show.S01E01.mkv", video(100 * ARTICLE, 43));
    let rig = Rig::new(video.articles.clone()).await;
    let (asked, held) = rig.nntp.hold_stat(video.id(3));
    let engine = rig.engine().await;
    let spec = rig.spec("Show", nzb::of(&[&video]), None);
    let id = spec.id.clone();
    engine.add_job(spec).await.unwrap();

    asked.await.unwrap();
    tokio::time::timeout(HELD, async {
        while rig.nntp.stat_commands() < 80 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("only {} checks went out", rig.nntp.stat_commands()));
    drop(held);
    completed(&finish(&engine, &id).await);
}
