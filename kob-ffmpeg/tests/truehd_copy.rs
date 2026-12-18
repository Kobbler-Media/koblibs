//! A Blu-ray title's TrueHD survives every stream copy into MP4: the mp4 muxer calls it
//! experimental and refuses the header unless told otherwise.

mod fixtures;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kob_ffmpeg::session::{SessionConfig, TranscodeSession};
use kob_ffmpeg::transcode::{HlsConfig, transcode_to_hls};

type Copy = fn(&Path, &Path) -> kob_ffmpeg::Result<PathBuf>;

fn session(input: &Path, dir: &Path) -> kob_ffmpeg::Result<PathBuf> {
    let session =
        TranscodeSession::start(input, SessionConfig::new(dir, 2.0).segment_duration(1.0))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while session.is_running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(e) = session.error() {
        return Err(kob_ffmpeg::FfmpegError::new(
            kob_ffmpeg::ffi::AVERROR_EXTERNAL,
            e,
        ));
    }
    Ok(session.gen_dir(0).join("init.mp4"))
}

fn hls(input: &Path, dir: &Path) -> kob_ffmpeg::Result<PathBuf> {
    transcode_to_hls(input, &HlsConfig::new(dir).segment_duration(1.0))?;
    Ok(dir.join("init.mp4"))
}

fn fragmented_mp4(input: &Path, dir: &Path) -> kob_ffmpeg::Result<PathBuf> {
    let out = dir.join("out.mp4");
    kob_ffmpeg::remux::remux_to_fragmented_mp4(input, &out, None)?;
    Ok(out)
}

fn probed_fragmented_mp4(input: &Path, dir: &Path) -> kob_ffmpeg::Result<PathBuf> {
    let out = dir.join("out.mp4");
    let probed = kob_ffmpeg::streaming::probe_and_hold(&format!("file:{}", input.display()))?;
    kob_ffmpeg::streaming::remux_probed_to_fragmented_mp4(probed, &out, None)?;
    Ok(out)
}

fn plain_mp4(input: &Path, dir: &Path) -> kob_ffmpeg::Result<PathBuf> {
    let out = dir.join("out.mp4");
    kob_ffmpeg::remux::remux(input, &out, None)?;
    Ok(out)
}

fn probed_mp4(input: &Path, dir: &Path) -> kob_ffmpeg::Result<PathBuf> {
    let out = dir.join("out.mp4");
    let probed = kob_ffmpeg::streaming::probe_and_hold(&format!("file:{}", input.display()))?;
    kob_ffmpeg::streaming::remux_probed_to_file(probed, &out, None)?;
    Ok(out)
}

#[test]
fn every_copy_into_mp4_keeps_truehd() {
    let cases: [(&str, Copy); 6] = [
        ("session", session),
        ("transcode_to_hls", hls),
        ("remux_to_fragmented_mp4", fragmented_mp4),
        ("remux_probed_to_fragmented_mp4", probed_fragmented_mp4),
        ("remux", plain_mp4),
        ("remux_probed_to_file", probed_mp4),
    ];
    let input = fixtures::truehd_ts();
    let failures: Vec<String> = cases
        .into_iter()
        .filter_map(|(name, copy)| {
            let dir = tempfile::tempdir().unwrap();
            let codecs = copy(&input, dir.path()).and_then(|out| kob_ffmpeg::probe::probe(&out));
            match codecs {
                Ok(p) if p.audio_streams.first().is_some_and(|a| a.codec == "truehd") => None,
                Ok(p) => Some(format!("{name}: audio {:?}", p.audio_streams)),
                Err(e) => Some(format!("{name}: {e}")),
            }
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}
