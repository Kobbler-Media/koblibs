//! Broadcast timestamps step back by a frame or two where a packet is damaged, where a tune
//! lands mid-frame, and where programmes are spliced. None of it may end a transcode or
//! leave sound and picture apart.

mod fixtures;

use fixtures::Damage;
use kob_ffmpeg::audio::split_audio_segment;
use kob_ffmpeg::format::input::InputContext;
use kob_ffmpeg::format::io_context::CustomIoContext;
use kob_ffmpeg::iptv::{concat_segments, record_and_encode, record_stream, transcode_to_file};
use kob_ffmpeg::session::{SessionConfig, TranscodeSession};
use kob_ffmpeg::transcode::{HlsConfig, HlsWindow, transcode_to_hls, transcode_to_hls_from_ctx};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
enum Pipeline {
    Live,
    Vod,
    CopiedAudio,
    CopiedVideo,
    Session,
    Remux,
    Recording,
    RecordingInSegments,
    RecordingCopied,
    RecordingReencoded,
}

const PIPELINES: [Pipeline; 10] = [
    Pipeline::Live,
    Pipeline::Vod,
    Pipeline::CopiedAudio,
    Pipeline::CopiedVideo,
    Pipeline::Session,
    Pipeline::Remux,
    Pipeline::Recording,
    Pipeline::RecordingInSegments,
    Pipeline::RecordingCopied,
    Pipeline::RecordingReencoded,
];

impl Pipeline {
    fn run(self, input: &Path, dir: &Path) -> Result<PathBuf, String> {
        let config = HlsConfig::new(dir).segment_duration(1.0);
        let transcoded = match self {
            Pipeline::Live => {
                let mut config = config
                    .video_encoder("libx264")
                    .audio_encoder("aac")
                    .hls_window(HlsWindow::Dvr);
                config.live_source = true;
                let (tx, rx) = std::sync::mpsc::channel();
                for chunk in std::fs::read(input).unwrap().chunks(188 * 7) {
                    tx.send(chunk.to_vec()).unwrap();
                }
                drop(tx);
                let mut io = CustomIoContext::from_channel(rx).unwrap();
                let mut ctx = InputContext::open_custom(&mut io).unwrap();
                ctx.find_stream_info().unwrap();
                transcode_to_hls_from_ctx(ctx, &config)
            }
            Pipeline::Vod => {
                transcode_to_hls(input, &config.video_encoder("libx264").audio_encoder("aac"))
            }
            Pipeline::CopiedAudio => transcode_to_hls(input, &config.video_encoder("libx264")),
            Pipeline::CopiedVideo => transcode_to_hls(input, &config.audio_encoder("aac")),
            Pipeline::Session => return run_session(input, dir),
            Pipeline::Remux => {
                let output = dir.join("remux.mp4");
                return finished(kob_ffmpeg::remux::remux(input, &output, None), output);
            }
            Pipeline::Recording => {
                let output = dir.join("recording.mp4");
                return finished(record(input, &output), output);
            }
            Pipeline::RecordingInSegments => {
                let (first, second) = (dir.join("a.mp4"), dir.join("b.mp4"));
                let output = dir.join("joined.mp4");
                let joined = record(input, &first)
                    .and_then(|_| record(input, &second))
                    .and_then(|_| concat_segments(&[&first, &second], &output));
                return finished(joined, output);
            }
            Pipeline::RecordingCopied => {
                let output = dir.join("recording.ts");
                let url = input.to_str().unwrap();
                return finished(
                    record_stream(url, &output, None, None, &mut |_| true),
                    output,
                );
            }
            Pipeline::RecordingReencoded => {
                let output = dir.join("recording.mkv");
                let encoded = transcode_to_file(input, &output, "libx264", "aac", 128_000, None);
                return finished(encoded, output);
            }
        };
        transcoded
            .map(|result| result.playlist_path)
            .map_err(|e| e.to_string())
    }
}

fn record(input: &Path, output: &Path) -> kob_ffmpeg::Result<()> {
    let url = input.to_str().unwrap();
    record_and_encode(url, output, "libx264", "aac", 128_000, None, None).map(|_| ())
}

fn finished<T>(result: kob_ffmpeg::Result<T>, output: PathBuf) -> Result<PathBuf, String> {
    result.map(|_| output).map_err(|e| e.to_string())
}

fn run_session(input: &Path, dir: &Path) -> Result<PathBuf, String> {
    let config = SessionConfig::new(dir, 3.0)
        .segment_duration(1.0)
        .video_encoder("libx264")
        .audio_encoder("aac");
    let session = TranscodeSession::start(input, config).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while session.is_running() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    match session.error() {
        Some(e) => Err(e),
        None => Ok(session
            .gen_dir(session.current_generation())
            .join("stream.m3u8")),
    }
}

/// How far the tone lands after the cut to white it was recorded with, in seconds.
fn tone_behind_picture(playlist: &Path) -> Result<f64, String> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-nostats", "-i"])
        .arg(playlist)
        .args([
            "-vf",
            "blackdetect=d=0.1",
            "-af",
            "silencedetect=n=-30dB:d=0.1",
        ])
        .args(["-f", "null", "-"])
        .output()
        .expect("ffmpeg must be available");
    let log = String::from_utf8_lossy(&out.stderr);
    let reading = |key: &str| {
        log.split_once(key)
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .and_then(|n| n.parse::<f64>().ok())
            .ok_or_else(|| format!("no {key} in {log}"))
    };
    Ok(reading("silence_end: ")? - reading("black_end:")?)
}

fn outcome(damage: Damage, pipeline: Pipeline) -> Result<f64, String> {
    let dir = tempfile::tempdir().unwrap();
    let playlist = pipeline.run(&fixtures::damaged_broadcast(damage), dir.path())?;
    tone_behind_picture(&playlist)
}

#[test]
fn small_timestamp_steps_neither_end_the_transcode_nor_shift_the_sound() {
    let damages = [
        Damage::None,
        Damage::JoinedMidFrame,
        Damage::JoinedMidGop,
        Damage::AudioFrameGarbled,
        Damage::AudioBytesLost,
        Damage::AudioGap,
        Damage::SplicedBack { millis: 300 },
    ];
    let mut broken = Vec::new();
    for damage in damages {
        for pipeline in PIPELINES {
            match outcome(damage, pipeline) {
                Ok(skew) if skew.abs() < 0.045 => {}
                other => broken.push(format!("{damage:?} / {pipeline:?}: {other:?}")),
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// The encoder counts samples, whatever time base its source or its container keeps.
#[test]
fn an_extracted_segment_lasts_as_long_as_it_was_cut() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("segment.m4a");
    let input = fixtures::damaged_broadcast(Damage::None);
    split_audio_segment(&input, &output, 0.0, 60.0, "aac", 2, None).unwrap();
    let probed = kob_ffmpeg::probe::probe(&output).unwrap();
    let lasts = probed.format.duration_seconds.unwrap();
    assert!((lasts - 3.0).abs() < 0.1, "{lasts}s");
}

/// The caller restarts behind a discontinuity; swallowing the jump would mute the stream
/// until its timestamps had caught up.
#[test]
fn a_broadcast_that_jumps_far_back_still_ends_the_transcode() {
    for pipeline in [Pipeline::Live, Pipeline::Vod, Pipeline::Session] {
        let error = outcome(Damage::SplicedBack { millis: 10_000 }, pipeline).unwrap_err();
        assert!(error.contains("Invalid argument"), "{pipeline:?}: {error}");
    }
}
