use std::time::Duration;

use kob_usenet::ImportMode;

use crate::nzb;
use crate::post::{ARTICLE, Posted, articles, video};
use crate::rar::{self, Member};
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

#[tokio::test]
async fn an_import_asks_for_what_it_reads_next_while_a_first_article_is_on_its_way() {
    let film = video(17 * ARTICLE, 51);
    let member = |name, data| Member { name, data };
    let inner = rar::stored(&[member("Show.S01E01.mkv", &film)], 6 * ARTICLE);
    let names: Vec<String> = (0..inner.volumes.len())
        .map(|i| rar::volume_name("show.s01e01", i, inner.volumes.len()))
        .collect();
    let nested: Vec<Member<'_>> = names
        .iter()
        .zip(&inner.volumes)
        .map(|(name, volume)| member(name, volume))
        .collect();
    let outer = rar::stored(&nested, 30 * ARTICLE);
    let volume = Posted::new("rar", "Show.S01E01.rar", outer.volumes[0].clone());
    let header = |member: usize| {
        let at = outer.pieces[member][0].at / ARTICLE;
        volume.articles[at..=at].to_vec()
    };
    let slow = Posted::new("slow", "Extra.mkv", video(8 * ARTICLE, 53));
    let ahead = [
        ("the last article", slow.articles[7..].to_vec()),
        ("the second header", header(1)),
        ("the third header", header(2)),
    ];
    for mode in [ImportMode::Stream, ImportMode::Download] {
        let rig = Rig::new(articles([&volume, &slow])).await;
        for (_, wanted) in &ahead {
            rig.count_bodies(wanted);
        }
        let (asked, held) = rig.nntp.hold_article(slow.id(0));
        let engine = rig.engine().await;
        let posts = nzb::of(&[&volume, &slow]);
        let import = engine.import(Some(&posts), None, "Show", None, mode);
        let watch = async {
            asked.await.unwrap();
            for (what, wanted) in &ahead {
                tokio::time::timeout(HELD, async {
                    while rig.bodies(wanted) == 0 {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap_or_else(|_| panic!("{mode:?}: {what} waits for the held article"));
            }
            drop(held);
        };
        let (release, ()) = tokio::join!(import, watch);
        assert_eq!(release.unwrap().outputs.len(), 2, "{mode:?}");
        for (what, wanted) in &ahead {
            assert_eq!(rig.bodies(wanted), 1, "{mode:?}: {what} is fetched once");
        }
    }
}

#[tokio::test]
async fn a_download_starts_while_its_articles_are_still_being_checked() {
    let video = Posted::new("e01", "Show.S01E01.mkv", video(100 * ARTICLE, 44));
    let rig = Rig::new(video.articles.clone()).await;
    let (asked, held) = rig.nntp.hold_stat(video.id(50));
    let engine = rig.engine().await;
    let spec = rig.spec("Show", nzb::of(&[&video]), None);
    let id = spec.id.clone();
    engine.add_job(spec).await.unwrap();

    asked.await.unwrap();
    tokio::time::timeout(HELD, async {
        while engine.job(&id).unwrap().bytes_done == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("articles are written while one check is held");
    drop(held);
    let dir = completed(&finish(&engine, &id).await);
    assert_file(&dir, "Show.S01E01.mkv", &video.data);
}

#[tokio::test]
async fn an_import_does_not_check_for_articles_it_has_just_read() {
    let video = Posted::new("e01", "Show.S01E01.mkv", video(12 * ARTICLE, 45));
    let rig = Rig::new(video.articles.clone()).await;
    let edges = [0, 11].map(|part| rig.nntp.hold_stat(video.id(part)));
    let engine = rig.engine().await;
    let posts = nzb::of(&[&video]);
    let import = engine.import(Some(&posts), None, "Show", None, ImportMode::Stream);
    let release = tokio::time::timeout(HELD, import).await;
    assert_eq!(release.expect("no check is held").unwrap().outputs.len(), 1);
    assert!(rig.nntp.stat_commands() > 0, "the rest is still sampled");
    drop(edges);
}

#[tokio::test]
async fn an_odd_sized_member_costs_an_import_one_more_wait_not_one_per_header() {
    let sizes = [6, 2, 6, 6].map(|articles| articles * ARTICLE);
    let data: Vec<Vec<u8>> = (0..)
        .zip(sizes)
        .map(|(i, len)| video(len, 60 + i))
        .collect();
    let names: Vec<String> = (1..=sizes.len())
        .map(|i| format!("Show.S01E0{i}.mkv"))
        .collect();
    let members: Vec<Member<'_>> = names
        .iter()
        .zip(&data)
        .map(|(name, data)| Member { name, data })
        .collect();
    let set = rar::stored(&members, 30 * ARTICLE);
    let volume = Posted::new("rar", "Show.S01.rar", set.volumes[0].clone());
    let header = |member: usize| set.pieces[member][0].at / ARTICLE;
    let rig = Rig::new(volume.articles.clone()).await;
    let last = volume.articles[header(3)..=header(3)].to_vec();
    rig.count_bodies(&last);
    let (asked, held) = rig.nntp.hold_article(volume.id(header(2)));
    let engine = rig.engine().await;
    let posts = nzb::of(&[&volume]);
    let import = engine.import(Some(&posts), None, "Show", None, ImportMode::Stream);
    let watch = async {
        asked.await.unwrap();
        tokio::time::timeout(HELD, async {
            while rig.bodies(&last) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the header after the held one is asked for");
        drop(held);
    };
    let (release, ()) = tokio::join!(import, watch);
    assert_eq!(release.unwrap().outputs.len(), 4);
}
