use crate::nzb;
use crate::post::{ARTICLE, Posted, video};
use crate::repair::Protected;
use crate::support::{Rig, failed, finish};

#[tokio::test]
async fn damage_beyond_par2_capacity_fails_from_the_stat_probe_while_the_bulk_is_on_its_way() {
    let release = Protected::new(
        vec![
            Posted::new("e01", "Show.S01E01.mkv", video(12 * ARTICLE + 500, 41)),
            Posted::new("e02", "Show.S01E02.mkv", video(12 * ARTICLE + 7, 42)),
        ],
        "Show",
        &[(0, 2)],
    );
    let gone: Vec<String> = release
        .files
        .iter()
        .flat_map(|f| (2..10).map(|part| f.id(part).to_owned()))
        .collect();
    let rig =
        Rig::new(release.articles_without(&gone.iter().map(String::as_str).collect::<Vec<_>>()))
            .await;
    let (_asked, _held) = rig.nntp.hold_article(release.files[1].id(11));
    let engine = rig.engine().await;
    let spec = rig.spec("Show", nzb::of(&release.posts()), None);
    let id = spec.id.clone();
    engine.add_job(spec).await.unwrap();

    let error = failed(&finish(&engine, &id).await);
    assert!(error.contains("hopeless"), "{error}");
    assert!(!rig.dest.path().join("Show").exists());
}
