//! The in-process stand-ins for kobbler's last `ffmpeg` command lines: tagged and
//! chaptered remux (m4b mux, MP3 Xing repair), the streamed fMP4 remux for browsers, and
//! frame grabs from an input the caller opened.

mod fixtures;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kob_ffmpeg::ffi;
use kob_ffmpeg::format::input::{InputContext, MediaType};
use kob_ffmpeg::remux::{ChapterMark, RemuxOptions, remux_to_fmp4_stream, remux_with};

fn ffmpeg(args: &[&str], out: &Path) {
    let status = std::process::Command::new("ffmpeg")
        .args(args)
        .arg("-y")
        .arg(out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("ffmpeg must be available");
    assert!(status.success(), "ffmpeg failed making {out:?}");
}

/// Raw ADTS AAC, as book-cast chapters are rendered.
fn adts(dir: &Path, secs: u32) -> PathBuf {
    let path = dir.join("book.aac");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency=440:duration={secs}"),
            "-c:a",
            "aac",
            "-b:a",
            "32k",
            "-f",
            "adts",
        ],
        &path,
    );
    path
}

#[test]
fn remux_with_writes_tags_and_chapters_into_an_m4b() {
    let dir = tempfile::tempdir().unwrap();
    let input = adts(dir.path(), 3);
    let output = dir.path().join("book.m4b");
    let chapters = [
        ChapterMark {
            start_ms: 0,
            end_ms: 1500,
            title: "One; with = signs".to_string(),
        },
        ChapterMark {
            start_ms: 1500,
            end_ms: 3000,
            title: "Two".to_string(),
        },
    ];
    remux_with(
        &input,
        &output,
        &RemuxOptions {
            format: Some("ipod"),
            muxer_options: &[("movflags", "+faststart")],
            tags: &[
                ("title", "The Book"),
                ("album_artist", "An Author"),
                ("composer", "Full cast"),
            ],
            chapters: &chapters,
            ..RemuxOptions::default()
        },
        None,
    )
    .unwrap();

    let probe = kob_ffmpeg::probe::probe(&output).unwrap();
    assert_eq!(probe.audio_streams.len(), 1);
    assert_eq!(probe.audio_streams[0].codec, "aac");
    let duration = probe.format.duration_seconds.unwrap();
    assert!((duration - 3.0).abs() < 0.2, "duration {duration}");
    let titles: Vec<_> = probe.chapters.iter().map(|c| c.title.clone()).collect();
    assert_eq!(
        titles,
        [
            Some("One; with = signs".to_string()),
            Some("Two".to_string())
        ]
    );
    assert!((probe.chapters[1].start_seconds - 1.5).abs() < 0.01);

    let ctx = InputContext::open_path(&output).unwrap();
    let tags = ctx.metadata();
    assert_eq!(tags.get("title").as_deref(), Some("The Book"));
    assert_eq!(tags.get("album_artist").as_deref(), Some("An Author"));
    assert_eq!(tags.get("composer").as_deref(), Some("Full cast"));
}

#[test]
fn remux_with_copy_tags_keeps_an_mp3s_id3_tags_and_cover() {
    let dir = tempfile::tempdir().unwrap();
    let cover = dir.path().join("cover.png");
    ffmpeg(
        &["-f", "lavfi", "-i", "color=c=red:s=64x64", "-frames:v", "1"],
        &cover,
    );
    let input = dir.path().join("tagged.mp3");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-i",
            cover.to_str().unwrap(),
            "-map",
            "0:a",
            "-map",
            "1:v",
            "-c:a",
            "libmp3lame",
            "-b:a",
            "64k",
            "-c:v",
            "png",
            "-disposition:v",
            "attached_pic",
            "-metadata",
            "title=Chapter Title",
            "-metadata",
            "artist=Somebody",
            "-write_xing",
            "0",
        ],
        &input,
    );
    let output = dir.path().join("repaired.mp3");
    remux_with(
        &input,
        &output,
        &RemuxOptions {
            format: Some("mp3"),
            muxer_options: &[("write_xing", "1")],
            copy_tags: true,
            ..RemuxOptions::default()
        },
        None,
    )
    .unwrap();

    let head = std::fs::read(&output).unwrap();
    let head = &head[..head.len().min(16 * 1024)];
    let tagged = |tag: &[u8]| head.windows(4).any(|w| w == tag);
    assert!(
        tagged(b"Xing") || tagged(b"Info"),
        "Xing/Info header written"
    );

    let ctx = InputContext::open_path(&output).unwrap();
    let tags = ctx.metadata();
    assert_eq!(tags.get("title").as_deref(), Some("Chapter Title"));
    assert_eq!(tags.get("artist").as_deref(), Some("Somebody"));
    let cover = ctx
        .streams()
        .find(|s| s.codec_type() == MediaType::Video)
        .expect("cover kept");
    assert_ne!(
        cover.disposition() & ffi::AV_DISPOSITION_ATTACHED_PIC as i32,
        0,
        "cover kept as an attached picture"
    );
}

fn collect_fmp4_with(
    input: InputContext,
    audio: Option<u32>,
    encoder: &str,
) -> (kob_ffmpeg::Result<()>, Vec<u8>) {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let sink_bytes = bytes.clone();
    let result = remux_to_fmp4_stream(
        input,
        audio,
        encoder,
        Box::new(move |chunk| {
            sink_bytes.lock().unwrap().extend_from_slice(chunk);
            true
        }),
        None,
    );
    let bytes = std::mem::take(&mut *bytes.lock().unwrap());
    (result, bytes)
}

fn collect_fmp4(input: InputContext, audio: Option<u32>) -> (kob_ffmpeg::Result<()>, Vec<u8>) {
    collect_fmp4_with(input, audio, "aac")
}

fn probe_bytes(dir: &Path, bytes: &[u8]) -> (PathBuf, kob_ffmpeg::ProbeResult) {
    let path = dir.join("streamed.mp4");
    std::fs::write(&path, bytes).unwrap();
    let probe = kob_ffmpeg::probe::probe(&path).unwrap();
    (path, probe)
}

#[test]
fn fmp4_stream_copies_video_and_encodes_the_chosen_audio_to_aac() {
    let dir = tempfile::tempdir().unwrap();
    // Stream 1 is quiet, stream 2 loud: the loudness of the output says which was taken.
    let input = InputContext::open_path(&fixtures::dubbed_mkv()).unwrap();
    let (result, bytes) = collect_fmp4(input, Some(2));
    result.unwrap();
    assert_eq!(&bytes[4..8], b"ftyp");

    let (path, probe) = probe_bytes(dir.path(), &bytes);
    assert_eq!(probe.video_streams.len(), 1);
    assert_eq!(probe.video_streams[0].codec, "h264");
    assert_eq!(probe.audio_streams.len(), 1);
    assert_eq!(probe.audio_streams[0].codec, "aac");
    // The dub tracks are mono, and stay so.
    assert_eq!(probe.audio_streams[0].channels, 1);
    let duration = probe.format.duration_seconds.unwrap();
    assert!((duration - 4.0).abs() < 0.3, "duration {duration}");

    let loud = kob_ffmpeg::audio::measure_loudness(&path, None).unwrap()[0]
        .loudness
        .integrated_lufs
        .unwrap();
    let quiet_input = InputContext::open_path(&fixtures::dubbed_mkv()).unwrap();
    let (result, quiet_bytes) = collect_fmp4(quiet_input, Some(1));
    result.unwrap();
    let quiet_dir = tempfile::tempdir().unwrap();
    let (quiet_path, _) = probe_bytes(quiet_dir.path(), &quiet_bytes);
    let quiet = kob_ffmpeg::audio::measure_loudness(&quiet_path, None).unwrap()[0]
        .loudness
        .integrated_lufs
        .unwrap();
    assert!(loud > quiet + 10.0, "loud {loud} vs quiet {quiet}");
}

#[test]
fn fmp4_stream_keeps_the_chosen_audio_track_language() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("dubbed.mkv");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=1:size=160x120:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:duration=1",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-metadata:s:a:0",
            "language=ita",
            "-metadata:s:a:1",
            "language=eng",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "ac3",
        ],
        &input,
    );
    let (result, bytes) = collect_fmp4(InputContext::open_path(&input).unwrap(), Some(2));
    result.unwrap();
    let (_, probe) = probe_bytes(dir.path(), &bytes);
    assert_eq!(probe.audio_streams.len(), 1);
    assert_eq!(probe.audio_streams[0].language.as_deref(), Some("eng"));
}

#[test]
fn fmp4_stream_follows_an_ac3_track_that_changes_layout() {
    let dir = tempfile::tempdir().unwrap();
    let input = InputContext::open_path(&fixtures::ac3_channel_change_with_video_mkv()).unwrap();
    let (result, bytes) = collect_fmp4(input, None);
    result.unwrap();
    let (_, probe) = probe_bytes(dir.path(), &bytes);
    assert_eq!(probe.audio_streams.len(), 1);
    let duration = probe.format.duration_seconds.unwrap();
    assert!(duration > 1.5, "duration {duration}");
}

/// 5.1 as AC3 and E-AC3 carry it: side surrounds, which the native AAC encoder writes
/// with a program config element.
#[test]
fn fmp4_stream_keeps_5_1_surround() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("surround.mkv");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=2:size=160x120:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2:sample_rate=48000",
            "-filter_complex",
            "[1:a]pan=5.1(side)|FL=c0|FR=c0|FC=c0|LFE=c0|SL=c0|SR=c0[a]",
            "-map",
            "0:v",
            "-map",
            "[a]",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "ac3",
            "-shortest",
        ],
        &input,
    );
    // Every AAC encoder this FFmpeg has: kobbler asks for libfdk_aac where it is built in.
    let encoders: Vec<&str> = ["aac", "libfdk_aac"]
        .into_iter()
        .filter(|e| kob_ffmpeg::detect::encoder_available(e))
        .collect();
    for encoder in encoders {
        let (result, bytes) =
            collect_fmp4_with(InputContext::open_path(&input).unwrap(), None, encoder);
        result.unwrap_or_else(|e| panic!("{encoder}: {e}"));
        let (_, probe) = probe_bytes(dir.path(), &bytes);
        assert_eq!(probe.audio_streams.len(), 1, "{encoder}");
        assert_eq!(probe.audio_streams[0].codec, "aac", "{encoder}");
        assert_eq!(probe.audio_streams[0].channels, 6, "{encoder}");
    }
}

#[test]
fn fmp4_stream_takes_the_best_audio_for_an_index_that_is_not_audio() {
    let dir = tempfile::tempdir().unwrap();
    let input = InputContext::open_path(&fixtures::basic_video()).unwrap();
    let (result, bytes) = collect_fmp4(input, Some(0));
    result.unwrap();
    let (_, probe) = probe_bytes(dir.path(), &bytes);
    assert_eq!(probe.audio_streams.len(), 1);
}

#[test]
fn fmp4_stream_stops_when_the_sink_refuses() {
    let input = InputContext::open_path(&fixtures::minute_video()).unwrap();
    let written = Arc::new(Mutex::new(0usize));
    let counter = written.clone();
    let result = remux_to_fmp4_stream(
        input,
        None,
        "aac",
        Box::new(move |chunk| {
            let mut n = counter.lock().unwrap();
            *n += chunk.len();
            *n < 4096
        }),
        None,
    );
    assert!(result.is_err(), "a refused write ends the remux");
    let size = std::fs::metadata(fixtures::minute_video()).unwrap().len() as usize;
    assert!(*written.lock().unwrap() < size, "stopped before the end");
}

#[test]
fn frames_come_from_an_input_the_caller_opened() {
    let input =
        InputContext::open_with_options(fixtures::basic_video().to_str().unwrap(), &[]).unwrap();
    let frames = kob_ffmpeg::thumbnails::extract_frames_sequential_from(
        input,
        1.0,
        1.0,
        0.5,
        Some(160),
        4,
        true,
        None,
    )
    .unwrap();
    assert_eq!(frames.len(), 1);
    // The grid takes a frame up to 0.1 s before its slot.
    assert!(frames[0].timestamp_secs >= 0.9 - 1e-9);
    assert_eq!(frames[0].width, 160);
    assert_eq!(&frames[0].jpeg_data[..2], &[0xFF, 0xD8]);
}

#[test]
fn encoder_layout_is_the_source_or_its_nearest_supported() {
    use kob_ffmpeg::codec::encoder::audio_layout_for;
    use kob_ffmpeg::types::ChannelLayout;
    let surround = ChannelLayout::from_name("5.1(side)").unwrap();
    assert_eq!(surround.describe(), "5.1(side)");
    // Native AAC lists no layouts and writes any it is given.
    assert!(
        audio_layout_for("aac", &surround)
            .unwrap()
            .same_as(&surround)
    );
    // MP2 takes mono and stereo only: six channels fall back to stereo, mono stays.
    assert_eq!(audio_layout_for("mp2", &surround).unwrap().channels(), 2);
    let mono = ChannelLayout::mono();
    assert!(audio_layout_for("mp2", &mono).unwrap().same_as(&mono));
    // libfdk_aac lists 5.1 but not the side-surround 5.1 AC3 carries: same channel count.
    if kob_ffmpeg::detect::encoder_available("libfdk_aac") {
        let side = audio_layout_for("libfdk_aac", &surround).unwrap();
        assert_eq!(side.channels(), 6);
        assert_eq!(side.describe(), "5.1");
    }
    // A source with no layout is encoded as stereo.
    let unknown = ChannelLayout::default_for(0);
    assert_eq!(audio_layout_for("aac", &unknown).unwrap().channels(), 2);
}
