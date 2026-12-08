//! One playlist of a Blu-ray disc, opened through a path.

use kob_ffmpeg::format::input::bluray_playlist;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DISC: OnceLock<tempfile::TempDir> = OnceLock::new();

/// A synthetic BDMV folder: playlist 800 runs 181s with two audio tracks and
/// a PGS track, 250 runs 61s of video, 0 runs 3s.
fn disc() -> PathBuf {
    let dir = DISC.get_or_init(|| {
        let dir = tempfile::tempdir().expect("temp dir");
        let archive = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/bluray.tar.gz");
        let status = std::process::Command::new("tar")
            .arg("xzf")
            .arg(&archive)
            .arg("-C")
            .arg(dir.path())
            .status()
            .expect("tar must be available");
        assert!(status.success());
        dir
    });
    dir.path().to_path_buf()
}

#[test]
fn probes_the_named_playlist() {
    let main = kob_ffmpeg::probe::probe(&bluray_playlist(&disc(), 800)).unwrap();
    let duration = main.format.duration_seconds.unwrap();
    assert!((duration - 181.0).abs() < 1.0, "duration was {duration}");
    assert_eq!(
        main.audio_streams.iter().map(|a| a.id).collect::<Vec<_>>(),
        [0x1100, 0x1101]
    );
    assert_eq!(
        main.subtitle_streams
            .iter()
            .map(|s| s.id)
            .collect::<Vec<_>>(),
        [0x1200]
    );

    let extra = kob_ffmpeg::probe::probe(&bluray_playlist(&disc(), 250)).unwrap();
    let duration = extra.format.duration_seconds.unwrap();
    assert!((duration - 61.0).abs() < 1.0, "duration was {duration}");
    assert!(extra.audio_streams.is_empty());
}

// The playlist's clock starts at its clip's in-time, 600s; its keyframes are 10s apart.
#[test]
fn frames_are_timed_from_the_start_of_the_playlist() {
    let input =
        kob_ffmpeg::format::input::InputContext::open_path(&bluray_playlist(&disc(), 800)).unwrap();
    let frames = kob_ffmpeg::thumbnails::extract_frames_sequential_from(
        input,
        30.0,
        15.0,
        1.0,
        Some(80),
        4,
        true,
        None,
    )
    .unwrap();
    let at: Vec<f64> = frames.iter().map(|f| f.timestamp_secs).collect();
    assert!(
        !at.is_empty() && at.iter().all(|t| (30.0..45.5).contains(t)),
        "frames at {at:?}"
    );
}
