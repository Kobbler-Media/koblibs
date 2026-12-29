//! Test fixture generation — each fixture is generated exactly once via OnceLock.
//!
//! Tests in this crate are split across multiple `tests/*.rs` files, each its
//! own crate. Some test crates use only a subset of these fixtures, so suppress
//! dead-code warnings at the module level.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static FIXTURE_DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
static BASIC_VIDEO: OnceLock<PathBuf> = OnceLock::new();
static RICH_MKV: OnceLock<PathBuf> = OnceLock::new();
static AUDIO_SILENCE: OnceLock<PathBuf> = OnceLock::new();
static CHAPTERED_M4B: OnceLock<PathBuf> = OnceLock::new();
static CORRUPT_AUDIO_AVI: OnceLock<PathBuf> = OnceLock::new();
static AC3_CHANNEL_CHANGE: OnceLock<PathBuf> = OnceLock::new();
static AC3_CHANNEL_CHANGE_WITH_VIDEO: OnceLock<PathBuf> = OnceLock::new();
static INTERLACED_TS: OnceLock<PathBuf> = OnceLock::new();
static CLEAN_BROADCAST: OnceLock<PathBuf> = OnceLock::new();
static NEAR_BLACK_VIDEO: OnceLock<PathBuf> = OnceLock::new();
static MINUTE_VIDEO: OnceLock<PathBuf> = OnceLock::new();
static ASS_MKV: OnceLock<PathBuf> = OnceLock::new();
static HEVC_INBAND_PARAMS: OnceLock<PathBuf> = OnceLock::new();
static UNEVEN_GOP_VIDEO: OnceLock<PathBuf> = OnceLock::new();
static HDR10_VIDEO: OnceLock<PathBuf> = OnceLock::new();
static DUBBED_MKV: OnceLock<PathBuf> = OnceLock::new();
static FULL_HD_60: OnceLock<PathBuf> = OnceLock::new();
static TRUEHD_TS: OnceLock<PathBuf> = OnceLock::new();

fn fixture_dir() -> &'static Path {
    FIXTURE_DIR
        .get_or_init(|| tempfile::tempdir().expect("create fixture temp dir"))
        .path()
}

fn run_ffmpeg(args: &[&str], output: &Path) {
    let status = std::process::Command::new("ffmpeg")
        .args(args)
        .arg("-y")
        .arg(output)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("ffmpeg must be available");
    assert!(status.success(), "ffmpeg failed: {output:?}");
}

/// H.264 1920x1080 @ 60fps, 2 seconds: past level 4.1's macroblock rate.
pub fn full_hd_60() -> PathBuf {
    FULL_HD_60
        .get_or_init(|| {
            let path = fixture_dir().join("full_hd_60.mp4");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=2:size=1920x1080:rate=60",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// H.264, 20 seconds of a steady pan drawn at `rate`, then put through `filter`.
pub fn scrolling_video(name: &str, rate: u32, filter: &str) -> PathBuf {
    let path = fixture_dir().join(format!("scrolling_{name}.mkv"));
    // Finer than a frame's movement, the texture would stop looking further away after a skip.
    let source = format!(
        "gradients=size=640x360:rate={rate}:speed=0.00001:seed=1:nb_colors=8,\
         scroll=horizontal={},{filter}",
        0.12 / f64::from(rate)
    );
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            &source,
            "-t",
            "20",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
        ],
        &path,
    );
    path
}

/// H.264 320x240 @ 10fps + AAC audio, 2 seconds.
pub fn basic_video() -> PathBuf {
    BASIC_VIDEO
        .get_or_init(|| {
            let path = fixture_dir().join("basic.mp4");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=2:size=320x240:rate=10",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=2",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "40",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "32k",
                    "-shortest",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// H.264 160x120 @ 10fps with a keyframe every second + AAC audio, 60 seconds.
pub fn minute_video() -> PathBuf {
    MINUTE_VIDEO
        .get_or_init(|| {
            let path = fixture_dir().join("minute.mkv");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=60:size=160x120:rate=10",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=60",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "45",
                    "-g",
                    "10",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "32k",
                    "-shortest",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// H.264 320x240 @ 10fps, 2 seconds, no audio. First second: black except a
/// white band covering exactly 10% of the frame. Second second: all white.
///
/// The 0.90 black-pixel ratio sits under libavfilter's 0.98 `pic_th` default
/// and over anything <= 0.85, so the fixture separates a plumbed picture
/// threshold from an ignored one. The white tail is load-bearing: `blackdetect`
/// only attaches `lavfi.black_end` to the first non-black frame, so a run that
/// reaches EOF is logged but never reported as an interval.
pub fn near_black_video() -> PathBuf {
    NEAR_BLACK_VIDEO
        .get_or_init(|| {
            let path = fixture_dir().join("near_black.mp4");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=black:s=320x240:d=2:r=10,\
                     drawbox=x=0:y=0:w=320:h=24:color=white:t=fill,\
                     drawbox=x=0:y=0:w=320:h=240:color=white:t=fill:enable=gt(t\\,0.95)",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "0",
                    "-pix_fmt",
                    "yuv420p",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// MPEG-TS, 704x576 field-coded H.264 (field_order=tt) @ 25 fps + 48 kHz stereo
/// AAC, 4 seconds. Stands in for a 1080i25 broadcast capture.
///
/// The audio is deliberately already fltp/48000/stereo — exactly what the AAC
/// encoder asks for — so libavfilter inserts no conversion filter and the
/// buffersink link keeps the container's 1/90000 time base rather than
/// normalising it to 1/sample_rate. Real broadcast AC3 hits the same path;
/// ffmpeg's own AC3 encoder cannot stand in for it because it emits downmix
/// side data, which makes libavfilter renormalise the link and hides the bug.
pub fn interlaced_ts() -> PathBuf {
    INTERLACED_TS
        .get_or_init(|| {
            let path = fixture_dir().join("interlaced.ts");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=4:size=704x576:rate=50",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=4:sample_rate=48000",
                    "-vf",
                    "interlace",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "40",
                    "-flags",
                    "+ilme+ildct",
                    "-x264opts",
                    "tff=1",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "128k",
                    "-ac",
                    "2",
                    "-shortest",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// MKV: 1 video + 2 audio (eng/fra) + 1 subtitle (eng SRT) + 2 chapters.
pub fn rich_mkv() -> PathBuf {
    RICH_MKV
        .get_or_init(|| {
            let path = fixture_dir().join("rich.mkv");

            let srt = fixture_dir().join("test.srt");
            std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:01,000\nHello World\n\n2\n00:00:01,000 --> 00:00:02,000\nTest subtitle\n").unwrap();

            let ch = fixture_dir().join("chapters.txt");
            std::fs::write(&ch, ";FFMETADATA1\n\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1000\ntitle=Chapter 1\n\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=1000\nEND=2000\ntitle=Chapter 2\n").unwrap();

            let status = std::process::Command::new("ffmpeg")
                .args([
                    "-f", "lavfi", "-i", "testsrc2=duration=2:size=320x240:rate=10",
                    "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
                    "-f", "lavfi", "-i", "sine=frequency=880:duration=2",
                    "-i", srt.to_str().unwrap(),
                    "-i", ch.to_str().unwrap(),
                    "-map_metadata", "4",
                    "-c:v", "libx264", "-preset", "ultrafast", "-crf", "40",
                    "-c:a", "aac", "-b:a", "32k", "-c:s", "srt",
                    "-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:s",
                    "-metadata:s:a:0", "language=eng", "-metadata:s:a:0", "title=English",
                    "-metadata:s:a:1", "language=fra", "-metadata:s:a:1", "title=French",
                    "-metadata:s:s:0", "language=eng",
                    "-shortest", "-y",
                ])
                .arg(&path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("ffmpeg");
            assert!(status.success(), "failed to generate rich.mkv");
            path
        })
        .clone()
}

pub fn mov_text_mp4() -> PathBuf {
    static MOV_TEXT_MP4: OnceLock<PathBuf> = OnceLock::new();
    MOV_TEXT_MP4
        .get_or_init(|| {
            let dir = fixture_dir();
            let path = dir.join("mov_text.mp4");
            let first = dir.join("mov_text_eng.srt");
            let second = dir.join("mov_text_fra.srt");
            std::fs::write(
                &first,
                "1\n00:00:00,250 --> 00:00:01,000\nHello, world!\n\n2\n00:00:01,500 --> 00:00:02,250\nSecond line\n",
            )
            .unwrap();
            std::fs::write(
                &second,
                "1\n00:00:00,500 --> 00:00:01,750\nBonjour, café !\n",
            )
            .unwrap();

            run_ffmpeg(
                &[
                    "-f", "lavfi", "-i", "color=size=32x32:rate=4:duration=3",
                    "-i", first.to_str().unwrap(), "-i", second.to_str().unwrap(),
                    "-map", "0:v", "-map", "1:s", "-map", "2:s",
                    "-c:v", "libx264", "-c:s", "mov_text",
                    "-metadata:s:s:0", "language=eng", "-metadata:s:s:1", "language=fra",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// [`mov_text_mp4`] with each subtitle track's opening sample, the gap before its first cue, cut
/// to 0 bytes. The spec wants at least a 2-byte text length there.
pub fn mov_text_empty_sample_mp4() -> PathBuf {
    static MOV_TEXT_EMPTY_SAMPLE: OnceLock<PathBuf> = OnceLock::new();
    MOV_TEXT_EMPTY_SAMPLE
        .get_or_init(|| {
            let mut mp4 = std::fs::read(mov_text_mp4()).unwrap();
            let boxes: Vec<usize> = mp4
                .windows(4)
                .enumerate()
                .filter_map(|(at, tag)| (tag == b"stsz").then_some(at))
                .collect();
            let mut emptied = 0;
            for at in boxes {
                // After the tag: version and flags, fixed size, count, then one size per sample.
                let read = |pos: usize| u32::from_be_bytes(mp4[pos..pos + 4].try_into().unwrap());
                let first = at + 16;
                if read(at + 8) == 0 && read(first) == 2 {
                    mp4[first..first + 4].fill(0);
                    emptied += 1;
                }
            }
            assert_eq!(emptied, 2, "both subtitle tracks open with a gap");
            let path = fixture_dir().join("mov_text_empty_sample.mp4");
            std::fs::write(&path, mp4).unwrap();
            path
        })
        .clone()
}

/// MP3 with ~1s silence gap: 0.5s tone + 1s silence + 0.5s tone.
pub fn audio_with_silence() -> PathBuf {
    AUDIO_SILENCE
        .get_or_init(|| {
            let path = fixture_dir().join("silence.mp3");
            run_ffmpeg(
                &[
                    "-f", "lavfi", "-i",
                    "sine=frequency=440:duration=0.5,apad=pad_dur=1[s1];sine=frequency=880:duration=0.5[s2];[s1][s2]concat=n=2:v=0:a=1",
                    "-c:a", "libmp3lame", "-b:a", "64k",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// M4B audiobook: AAC 3 seconds, 2 chapters.
pub fn chaptered_m4b() -> PathBuf {
    CHAPTERED_M4B
        .get_or_init(|| {
            let path = fixture_dir().join("book.m4b");
            let ch = fixture_dir().join("m4b_chapters.txt");
            std::fs::write(&ch, ";FFMETADATA1\n\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1500\ntitle=Chapter One\n\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=1500\nEND=3000\ntitle=Chapter Two\n").unwrap();

            let status = std::process::Command::new("ffmpeg")
                .args([
                    "-f", "lavfi", "-i", "sine=frequency=440:duration=3",
                    "-i", ch.to_str().unwrap(),
                    "-map_metadata", "1",
                    "-c:a", "aac", "-b:a", "32k", "-y",
                ])
                .arg(&path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("ffmpeg");
            assert!(status.success(), "failed to generate book.m4b");
            path
        })
        .clone()
}

/// AVI with a few corrupted audio packets — simulates old AVI files with malformed data.
pub fn corrupt_audio_avi() -> PathBuf {
    CORRUPT_AUDIO_AVI
        .get_or_init(|| {
            let path = fixture_dir().join("corrupt_audio.avi");
            // Generate a clean AVI first
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=2:size=320x240:rate=10",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=2",
                    "-c:v",
                    "mpeg4",
                    "-c:a",
                    "mp3",
                    "-b:a",
                    "64k",
                ],
                &path,
            );
            // Corrupt a few audio packets by overwriting bytes in the middle of the file.
            // AVI interleaves audio/video chunks — corrupting a few spots in the
            // middle will hit some audio packets while leaving the container intact.
            let mut data = std::fs::read(&path).expect("read generated AVI");
            let len = data.len();
            // Corrupt 3 small regions in the middle third of the file
            for offset in [len / 3, len / 3 + 512, len * 2 / 3] {
                if offset + 16 < len {
                    for b in &mut data[offset..offset + 16] {
                        *b = 0xFF;
                    }
                }
            }
            std::fs::write(&path, &data).expect("write corrupted AVI");
            path
        })
        .clone()
}

/// AC3 MKV where the first frame is stereo but subsequent frames are 5.1 surround.
/// Reproduces the channel layout change bug where the decoder's probed parameters
/// don't match the actual decoded frame properties.
pub fn ac3_channel_change_mkv() -> PathBuf {
    AC3_CHANNEL_CHANGE
        .get_or_init(|| {
            let dir = fixture_dir();
            let stereo_ac3 = dir.join("ch_stereo.ac3");
            let surround_ac3 = dir.join("ch_surround.ac3");
            let mixed_ac3 = dir.join("ch_mixed.ac3");
            let path = dir.join("channel_change.mkv");

            // Generate a single stereo AC3 frame (~32ms at 48kHz)
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=0.032:sample_rate=48000",
                    "-c:a",
                    "ac3",
                    "-b:a",
                    "192k",
                    "-ac",
                    "2",
                ],
                &stereo_ac3,
            );

            // Generate 5.1 surround AC3 (2 seconds)
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=2:sample_rate=48000",
                    "-c:a",
                    "ac3",
                    "-b:a",
                    "384k",
                    "-ac",
                    "6",
                ],
                &surround_ac3,
            );

            // Raw-concatenate: stereo frame(s) followed by 5.1 frames.
            // AC3 is self-describing per-frame, so the decoder reads each frame's
            // own channel mode. This produces a stream where the channel layout
            // changes after the first frame.
            let mut data = std::fs::read(&stereo_ac3).expect("read stereo AC3");
            data.extend(std::fs::read(&surround_ac3).expect("read surround AC3"));
            std::fs::write(&mixed_ac3, &data).expect("write mixed AC3");

            // Remux to MKV (stream-copy preserves the raw AC3 frames)
            let status = std::process::Command::new("ffmpeg")
                .args(["-i", mixed_ac3.to_str().unwrap(), "-c:a", "copy", "-y"])
                .arg(&path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("ffmpeg");
            assert!(status.success(), "failed to generate channel_change.mkv");
            path
        })
        .clone()
}

/// [`ac3_channel_change_mkv`] under two seconds of H.264, for pipelines that want a video track.
pub fn ac3_channel_change_with_video_mkv() -> PathBuf {
    AC3_CHANNEL_CHANGE_WITH_VIDEO
        .get_or_init(|| {
            let path = fixture_dir().join("channel_change_video.mkv");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=2:size=320x240:rate=25",
                    "-i",
                    ac3_channel_change_mkv().to_str().unwrap(),
                    "-map",
                    "0:v",
                    "-map",
                    "1:a",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-g",
                    "25",
                    "-c:a",
                    "copy",
                    "-shortest",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// One second of 320x240 H.264 at 25 fps, encoded with the given x264 params.
/// `fake-interlaced=1` gives the "1080i film" case: a field-coded sequence header
/// over progressive frames, whose container and SEI both say progressive.
pub fn x264_clip(file_name: &str, x264_params: &str) -> PathBuf {
    let path = fixture_dir().join(file_name);
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=1:size=320x240:rate=25",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-x264-params",
            x264_params,
        ],
        &path,
    );
    path
}

/// MKV: 1 video + 1 ASS subtitle whose lines carry override tags and a hard line break.
pub fn ass_mkv() -> PathBuf {
    ASS_MKV
        .get_or_init(|| {
            let ass = fixture_dir().join("test.ass");
            std::fs::write(
                &ass,
                "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n\
                 [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                 Dialogue: 0,0:00:00.20,0:00:00.90,Default,,0,0,0,,{\\i1}Bonjour{\\i0} le monde\\Nligne deux\n\
                 Dialogue: 0,0:00:01.10,0:00:01.80,Default,,0,0,0,,Au revoir\n",
            )
            .unwrap();
            let path = fixture_dir().join("ass.mkv");
            run_ffmpeg(
                &[
                    "-f", "lavfi", "-i", "testsrc2=duration=2:size=64x64:rate=5",
                    "-i", ass.to_str().unwrap(),
                    "-c:v", "libx264", "-preset", "ultrafast", "-c:s", "ass",
                    "-map", "0:v", "-map", "1:s",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// HEVC 160x120 @ 10fps, 4 seconds, keyframe every second, tagged `hev1` with its
/// VPS/SPS/PPS only in-band: the `hvcC` record is cut down to its 23-byte header with no
/// parameter-set arrays, the way some web-dl packagers ship it.
pub fn hevc_inband_params() -> PathBuf {
    HEVC_INBAND_PARAMS
        .get_or_init(|| {
            let full = fixture_dir().join("hevc_full_hvcc.mp4");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=4:size=160x120:rate=10",
                    "-c:v",
                    "libx265",
                    "-preset",
                    "ultrafast",
                    "-x265-params",
                    "repeat-headers=1:keyint=10:log-level=error",
                    "-tag:v",
                    "hev1",
                ],
                &full,
            );
            let path = fixture_dir().join("hevc_inband_params.mp4");
            std::fs::write(&path, strip_hvcc_arrays(&std::fs::read(&full).unwrap())).unwrap();
            path
        })
        .clone()
}

// Shrinks the hvcC box in place and every ancestor box's size with it. Only valid while
// moov follows mdat (ffmpeg's default), so no chunk offset moves.
fn strip_hvcc_arrays(file: &[u8]) -> Vec<u8> {
    let find = |tag: &[u8], from: usize| {
        from + file[from..].windows(4).position(|w| w == tag).unwrap() - 4
    };
    let size_at = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let moov = find(b"moov", 0);
    assert!(find(b"mdat", 0) < moov, "moov must follow mdat");
    let hvcc = find(b"hvcC", moov);
    let mut record = file[hvcc + 8..hvcc + 8 + 22].to_vec();
    record.push(0);
    let removed = size_at(hvcc) - (8 + record.len());
    let mut out = file.to_vec();
    for tag in [
        b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsd", b"hev1",
    ] {
        let at = find(tag, moov);
        let size = size_at(at);
        assert!(at < hvcc && hvcc < at + size);
        out[at..at + 4].copy_from_slice(&((size - removed) as u32).to_be_bytes());
    }
    let mut stripped = out[..hvcc].to_vec();
    stripped.extend_from_slice(&((8 + record.len()) as u32).to_be_bytes());
    stripped.extend_from_slice(b"hvcC");
    stripped.extend_from_slice(&record);
    stripped.extend_from_slice(&out[hvcc + size_at(hvcc)..]);
    stripped
}

/// Keyframes of [`uneven_gop_video`]: uneven spacing, so a stream copy cut on them never
/// lines up with a fixed segment grid.
pub const UNEVEN_KEYFRAMES: [f64; 11] = [
    0.0, 8.7, 13.8, 20.4, 25.5, 34.1, 40.0, 46.8, 52.0, 57.3, 59.0,
];

/// H.264 160x120 @ 10fps, 60 seconds, keyframes only at [`UNEVEN_KEYFRAMES`] + AAC audio.
pub fn uneven_gop_video() -> PathBuf {
    UNEVEN_GOP_VIDEO
        .get_or_init(|| {
            let path = fixture_dir().join("uneven_gop.mp4");
            let keyframes = UNEVEN_KEYFRAMES.map(|k| k.to_string()).join(",");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=60:size=160x120:rate=10",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:duration=60",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "45",
                    "-x264-params",
                    "keyint=1000:min-keyint=1:scenecut=0",
                    "-force_key_frames",
                    &keyframes,
                    "-c:a",
                    "aac",
                    "-b:a",
                    "32k",
                    "-shortest",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// HEVC Main10 Dolby Vision profile 5, 256x144 @ 24fps, one second. FFmpeg can
/// only write an RPU it was handed, so this one is checked in: a testsrc2 picture
/// carrying the reshaping metadata of a real P5 stream, colour tags unspecified
/// like the files it stands in for.
pub fn dolby_vision_p5() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/dolby_vision_p5.mp4")
}

/// HEVC Main10 tagged BT.2020 / PQ, 256x144 @ 24fps, one second.
pub fn hdr10_video() -> PathBuf {
    HDR10_VIDEO
        .get_or_init(|| {
            let path = fixture_dir().join("hdr10.mp4");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=1:size=256x144:rate=24",
                    "-pix_fmt",
                    "yuv420p10le",
                    "-c:v",
                    "libx265",
                    "-x265-params",
                    "log-level=error:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// Three seconds of the same in-phase 1 kHz sine at `amplitude` on every channel of
/// `layout` (an ffmpeg layout name), as 16-bit PCM WAV.
pub fn in_phase_sine(layout: &str, amplitude: f64) -> PathBuf {
    let channels = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-show_entries",
            "stream=channels",
            "-of",
            "csv=p=0",
        ])
        .arg(format!("aevalsrc=0:s=48000:d=0.1:c={layout}"))
        .output()
        .expect("ffprobe must be available");
    let channels: usize = String::from_utf8_lossy(&channels.stdout)
        .trim()
        .parse()
        .expect("channel count");
    let pan = (0..channels)
        .map(|c| format!("c{c}=c0"))
        .collect::<Vec<_>>()
        .join("|");
    let path =
        fixture_dir().join(format!("sine_{layout}_{amplitude}.wav").replace(['(', ')'], "_"));
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("aevalsrc={amplitude}*sin(2*PI*1000*t):s=48000:d=3,pan={layout}|{pan}"),
            "-c:a",
            "pcm_s16le",
        ],
        &path,
    );
    path
}

/// MKV: 1 video + a quiet default-flagged dub (cze, 0.05 sine) ahead of the original
/// (eng, 0.5 sine, 20 dB louder), 4 seconds — a dub release's layout.
pub fn dubbed_mkv() -> PathBuf {
    DUBBED_MKV
        .get_or_init(|| {
            let path = fixture_dir().join("dubbed.mkv");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=4:size=160x120:rate=10",
                    "-f",
                    "lavfi",
                    "-i",
                    "aevalsrc=0.05*sin(2*PI*440*t):s=48000:d=4",
                    "-f",
                    "lavfi",
                    "-i",
                    "aevalsrc=0.5*sin(2*PI*440*t):s=48000:d=4",
                    "-map",
                    "0:v",
                    "-map",
                    "1:a",
                    "-map",
                    "2:a",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "40",
                    "-c:a",
                    "flac",
                    "-metadata:s:a:0",
                    "language=cze",
                    "-metadata:s:a:1",
                    "language=eng",
                    "-disposition:a:0",
                    "default",
                    "-disposition:a:1",
                    "0",
                    "-shortest",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// MPEG-TS: H.264 160x120 @ 10fps + TrueHD audio, 2 seconds — a Blu-ray title's pairing.
pub fn truehd_ts() -> PathBuf {
    TRUEHD_TS
        .get_or_init(|| {
            let path = fixture_dir().join("truehd.ts");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=duration=2:size=160x120:rate=10",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:sample_rate=48000:duration=2",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-crf",
                    "45",
                    "-g",
                    "10",
                    "-c:a",
                    "truehd",
                    "-strict",
                    "experimental",
                    "-shortest",
                ],
                &path,
            );
            path
        })
        .clone()
}

/// What is wrong with a [`damaged_broadcast`].
#[derive(Debug, Clone, Copy)]
pub enum Damage {
    None,
    /// AC-3 frames straddle PES packets, so the first one opens with the tail of a frame
    /// whose head aired before the tune.
    JoinedMidFrame,
    /// Sound from the tune on, pictures only from the next keyframe.
    JoinedMidGop,
    AudioFrameGarbled,
    /// Straddling frames, half of one lost in reception.
    AudioBytesLost,
    AudioGap,
    /// From the keyframe at one second on, every timestamp is this much earlier.
    SplicedBack {
        millis: i64,
    },
}

struct TsPacket {
    stream: i32,
    data: Vec<u8>,
    pts: i64,
    dts: i64,
    flags: i32,
}

/// Three seconds of MPEG-TS, H.264 and AC-3, going from black and silent to white with a
/// tone at 1.5 s.
pub fn damaged_broadcast(damage: Damage) -> PathBuf {
    let clean = CLEAN_BROADCAST
        .get_or_init(|| {
            let path = fixture_dir().join("broadcast.ts");
            run_ffmpeg(
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "color=black:s=320x240:r=25:d=1.5[a];color=white:s=320x240:r=25:d=1.5[b];[a][b]concat",
                    "-f",
                    "lavfi",
                    "-i",
                    "aevalsrc='0.5*sin(2764*t)*gte(t,1.5)|0.5*sin(2764*t)*gte(t,1.5)':s=48000:d=3",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-g",
                    "25",
                    "-c:a",
                    "ac3",
                    "-b:a",
                    "384k",
                ],
                &path,
            );
            path
        })
        .clone();

    let mut input = kob_ffmpeg::format::input::InputContext::open_path(&clean).unwrap();
    input.find_stream_info().unwrap();
    let mut packet = kob_ffmpeg::packet::Packet::new().unwrap();
    let mut video = Vec::new();
    let mut audio = Vec::new();
    while input.read_packet(&mut packet).unwrap() {
        let read = TsPacket {
            stream: packet.stream_index(),
            data: packet.data().to_vec(),
            pts: packet.pts(),
            dts: packet.dts(),
            flags: packet.flags(),
        };
        if read.stream == 0 {
            video.push(read);
        } else {
            audio.push(read);
        }
    }

    let mut spliced = None;
    match damage {
        Damage::None => {}
        Damage::JoinedMidFrame => straddle_pes(&mut audio),
        Damage::JoinedMidGop => {
            video.drain(..25);
        }
        Damage::AudioFrameGarbled => audio[20].data[..64].fill(0xFF),
        Damage::AudioBytesLost => {
            straddle_pes(&mut audio);
            let half = audio[20].data.len() / 2;
            audio[20].data.truncate(half);
        }
        Damage::AudioGap => {
            audio.drain(15..25);
        }
        Damage::SplicedBack { millis } => {
            let cut = video[25].pts;
            let mut after = video.split_off(25);
            after.extend(audio.split_off(audio.partition_point(|p| p.pts < cut)));
            for p in &mut after {
                p.pts -= millis * 90;
                p.dts -= millis * 90;
            }
            spliced = Some(after);
        }
    }
    video.extend(audio);

    let mut bytes = mux_ts(&input, video);
    if let Some(after) = spliced {
        bytes.extend(mux_ts(&input, after));
    }
    // Its own file every time: tests running side by side ask for the same damage.
    let file = tempfile::Builder::new()
        .suffix(".ts")
        .tempfile_in(fixture_dir())
        .unwrap();
    std::fs::write(file.path(), bytes).unwrap();
    file.into_temp_path().keep().unwrap()
}

/// Each PES timestamps the first frame that *starts* in it, so it carries the end of the
/// frame before and only the first half of its own.
fn straddle_pes(audio: &mut Vec<TsPacket>) {
    let mut tail = Vec::new();
    for packet in audio.iter_mut() {
        let next_tail = packet.data.split_off(packet.data.len() / 2);
        packet
            .data
            .splice(0..0, std::mem::replace(&mut tail, next_tail));
    }
    audio.remove(0);
}

fn mux_ts(input: &kob_ffmpeg::format::input::InputContext, mut packets: Vec<TsPacket>) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part.ts");
    let mut out = kob_ffmpeg::format::output::OutputContext::create_with_format(
        path.to_str().unwrap(),
        "mpegts",
    )
    .unwrap();
    out.set_option("pes_payload_size", "0").unwrap();
    for stream in input.streams() {
        out.add_stream_copy(&stream).unwrap();
    }
    out.write_header().unwrap();
    packets.sort_by_key(|p| p.dts);
    for p in &mut packets {
        let mut packet = kob_ffmpeg::packet::Packet::new().unwrap();
        unsafe {
            let raw = packet.as_mut_ptr();
            (*raw).data = p.data.as_mut_ptr();
            (*raw).size = p.data.len() as i32;
            (*raw).pts = p.pts;
            (*raw).dts = p.dts;
            (*raw).flags = p.flags;
            (*raw).stream_index = p.stream;
        }
        out.write_packet_interleaved(&mut packet).unwrap();
    }
    out.write_trailer().unwrap();
    std::fs::read(&path).unwrap()
}
