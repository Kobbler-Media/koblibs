//! IPTV stream operations: recording, live transcode.
//!
//! Handles network stream capture, single-pass record+encode to MP4,
//! segment concatenation, and live HLS transcoding from IPTV streams.

use std::collections::VecDeque;
use std::path::Path;

use crate::audio_track::{AudioTrack, TrackFormat};
use crate::codec::decoder::{DecodeResult, Decoder};
use crate::codec::encoder::{EncodeResult, Encoder, VideoEncoderConfig};
use crate::format::input::{InputContext, MediaType};
use crate::format::output::OutputContext;
use crate::frame::Frame;
use crate::packet::Packet;
use crate::probe::{self, ProbeOptions, ProbeResult};
use crate::{Result, ffi};

/// Probe an IPTV/network stream.
///
/// Uses shorter analysis duration and probe size suitable for live streams.
pub fn probe_stream(url: &str) -> Result<ProbeResult> {
    probe::probe_url_with_options(
        url,
        ProbeOptions {
            probesize: 131072,               // 128KB
            max_analyze_duration: 2_000_000, // 2 seconds
        },
    )
}

/// Result from a record+encode operation.
#[derive(Debug, Clone)]
pub struct RecordResult {
    /// Number of packets written to the output.
    pub packets_written: u64,
    /// Wall-clock seconds actually recorded.
    pub duration_recorded_secs: f64,
}

/// Record a network stream directly to an encoded file (single-pass).
///
/// Opens the network URL with reconnect options, decodes video+audio,
/// encodes with the specified codecs, and writes to the output file.
/// The output format is auto-detected from the file extension (e.g., `.mp4`).
/// For MP4 output, `movflags=+faststart` is set for streaming compatibility.
///
/// `max_duration_secs` limits recording by wall-clock time. A stream that dies, or a
/// cancelled run, still leaves a playable file of what had arrived.
pub fn record_and_encode(
    url: &str,
    output: &Path,
    video_encoder: &str,
    audio_encoder: &str,
    audio_bitrate: i64,
    max_duration_secs: Option<f64>,
    run: Option<&crate::progress::RunContext>,
) -> Result<RecordResult> {
    let mut in_ctx = InputContext::open_with_options(
        url,
        &[
            ("reconnect", "1"),
            ("reconnect_streamed", "1"),
            ("reconnect_delay_max", "30"),
        ],
    )?;
    in_ctx.find_stream_info()?;
    let mut out_ctx = create_output(output)?;
    let _ = out_ctx.set_option("movflags", "+faststart");
    let mut tracks = Tracks::open(
        &mut in_ctx,
        &mut out_ctx,
        video_encoder,
        audio_encoder,
        audio_bitrate,
    )?;

    let start_time = std::time::Instant::now();
    let mut packet = Packet::new()?;
    let stopped_by = loop {
        match tracks.next_packet(&mut in_ctx, &mut packet) {
            Ok(true) => {}
            Ok(false) => break None,
            Err(e) if out_ctx.packets_written() > 0 => break Some(e),
            Err(e) => return Err(e),
        }
        if let Err(e) = crate::progress::check_cancel(run) {
            break Some(e);
        }
        if max_duration_secs.is_some_and(|max| start_time.elapsed().as_secs_f64() >= max) {
            break None;
        }
        tracks.transcode(&packet, &mut out_ctx)?;
    };

    let finished = tracks
        .finish(&mut out_ctx)
        .and_then(|_| out_ctx.write_trailer());
    match (stopped_by, finished) {
        (_, Ok(())) => Ok(RecordResult {
            packets_written: out_ctx.packets_written(),
            duration_recorded_secs: start_time.elapsed().as_secs_f64(),
        }),
        (Some(stopped_by), Err(_)) => Err(stopped_by),
        (None, Err(e)) => Err(e),
    }
}

fn create_output(path: &Path) -> Result<OutputContext> {
    let path = path.to_str().ok_or_else(|| {
        crate::error::FfmpegError::new(ffi::AVERROR_EINVAL, "output path not valid UTF-8")
    })?;
    OutputContext::create(path)
}

/// The best video and audio stream of an input, each transcoded into an output stream.
struct Tracks {
    video: Option<(u32, VideoTrack)>,
    audio: Option<(u32, AudioTrack)>,
    /// Read while finding the audio's sample rate, ahead of everything still in the input.
    held_packets: VecDeque<Packet>,
}

impl Tracks {
    /// Also writes the output's header.
    fn open(
        in_ctx: &mut InputContext,
        out_ctx: &mut OutputContext,
        video_encoder: &str,
        audio_encoder: &str,
        audio_bitrate: i64,
    ) -> Result<Self> {
        let mut held_packets = VecDeque::new();
        let mut held_frames = VecDeque::new();
        let mut video = match in_ctx.find_best_stream(MediaType::Video) {
            Some(idx) => Some((idx, VideoTrack::open(in_ctx, idx, video_encoder, out_ctx)?)),
            None => None,
        };
        let mut audio = match in_ctx.find_best_stream(MediaType::Audio) {
            Some(idx) => {
                let track = AudioTrack::open(
                    in_ctx,
                    idx,
                    audio_encoder,
                    TrackFormat::Stereo {
                        bit_rate: audio_bitrate,
                    },
                    out_ctx,
                    &mut held_packets,
                    &mut held_frames,
                )?;
                Some((idx, track))
            }
            None => None,
        };

        // Broadcasts carry wall-clock timestamps. One origin for both streams: sound usually
        // starts ahead of the first keyframe, and has to stay that far ahead.
        if let Some(start) = in_ctx.start_time_us() {
            out_ctx.set_option("output_ts_offset", &format!("{}us", -start))?;
        }
        out_ctx.write_header()?;
        if let Some((_, video)) = video.as_mut() {
            video.start(out_ctx);
        }
        if let Some((_, audio)) = audio.as_mut() {
            audio.start(out_ctx);
            while let Some(mut frame) = held_frames.pop_front() {
                audio.encode(&mut frame, out_ctx)?;
            }
        }
        Ok(Self {
            video,
            audio,
            held_packets,
        })
    }

    fn next_packet(&mut self, in_ctx: &mut InputContext, packet: &mut Packet) -> Result<bool> {
        if let Some(held) = self.held_packets.pop_front() {
            *packet = held;
            return Ok(true);
        }
        in_ctx.read_packet(packet)
    }

    fn transcode(&mut self, packet: &Packet, out_ctx: &mut OutputContext) -> Result<()> {
        let stream = packet.stream_index() as u32;
        match (&mut self.video, &mut self.audio) {
            (Some((idx, video)), _) if *idx == stream => video.decode(packet, out_ctx),
            (_, Some((idx, audio))) if *idx == stream => audio.decode(packet, out_ctx),
            _ => Ok(()),
        }
    }

    fn finish(&mut self, out_ctx: &mut OutputContext) -> Result<()> {
        if let Some((_, video)) = self.video.as_mut() {
            video.finish(out_ctx)?;
        }
        if let Some((_, audio)) = self.audio.as_mut() {
            audio.finish(out_ctx)?;
        }
        Ok(())
    }
}

/// One video stream decoded and encoded at its own size and frame rate.
struct VideoTrack {
    dec: Decoder,
    enc: Encoder,
    out_idx: i32,
    out_tb: ffi::AVRational,
    frame: Frame,
    packet: Packet,
}

impl VideoTrack {
    fn open(
        in_ctx: &InputContext,
        idx: u32,
        codec_name: &str,
        out_ctx: &mut OutputContext,
    ) -> Result<Self> {
        let stream = in_ctx.stream(idx).unwrap();
        let dec = stream.decoder()?;
        let enc = Encoder::video(VideoEncoderConfig {
            codec_name: codec_name.to_string(),
            width: dec.width(),
            height: dec.height(),
            pixel_format: dec.pixel_format(),
            time_base: stream.time_base_native(),
            bit_rate: None,
            gop_size: None,
            global_header: out_ctx.requires_global_header(),
            quality: None,
            hw_frames_ctx: None,
            sample_aspect_ratio: None,
            frame_rate: crate::codec::encoder::output_frame_rate(stream.r_frame_rate(), false),
            color: unsafe {
                crate::filter::graph::VideoColorInfo::from_codec_parameters(
                    stream.codec_parameters(),
                )
            },
            options: Vec::new(),
        })?;
        let out_idx = out_ctx.add_stream_from_encoder(&enc)?;
        Ok(Self {
            out_tb: enc.time_base(),
            dec,
            enc,
            out_idx,
            frame: Frame::new()?,
            packet: Packet::new()?,
        })
    }

    /// After the header is written: the muxer may have changed the stream's time base.
    fn start(&mut self, out_ctx: &OutputContext) {
        self.out_tb = unsafe {
            ffi::kff_stream_time_base(
                *ffi::kff_fmt_streams(out_ctx.as_ptr()).add(self.out_idx as usize),
            )
        };
    }

    fn decode(&mut self, packet: &Packet, out_ctx: &mut OutputContext) -> Result<()> {
        self.dec.send_packet(packet)?;
        self.encode_decoded(out_ctx)
    }

    fn encode_decoded(&mut self, out_ctx: &mut OutputContext) -> Result<()> {
        while let DecodeResult::Frame = self.dec.receive_frame(&mut self.frame)? {
            self.enc.send_frame(&self.frame)?;
            self.write_encoded(out_ctx)?;
        }
        Ok(())
    }

    fn write_encoded(&mut self, out_ctx: &mut OutputContext) -> Result<()> {
        while let EncodeResult::Packet = self.enc.receive_packet(&mut self.packet)? {
            unsafe {
                let packet = self.packet.as_mut_ptr();
                (*packet).stream_index = self.out_idx;
                ffi::av_packet_rescale_ts(packet, self.enc.time_base(), self.out_tb);
            }
            out_ctx.write_packet_interleaved(&mut self.packet)?;
        }
        Ok(())
    }

    fn finish(&mut self, out_ctx: &mut OutputContext) -> Result<()> {
        self.dec.send_eof()?;
        self.encode_decoded(out_ctx)?;
        self.enc.send_eof()?;
        self.write_encoded(out_ctx)
    }
}

/// Concatenate multiple media segments into a single output file.
///
/// Uses the ffmpeg concat demuxer — writes a temporary file list, opens it
/// as a concat input, and copies all streams to the output (pure remux, no
/// re-encode). All segments must share the same codec configuration.
pub fn concat_segments(segments: &[&Path], output: &Path) -> Result<()> {
    if segments.is_empty() {
        return Err(crate::error::FfmpegError::new(
            ffi::AVERROR_EINVAL,
            "no segments to concatenate",
        ));
    }
    if segments.len() == 1 {
        // Single segment — just rename
        std::fs::rename(segments[0], output).map_err(|e| {
            crate::error::FfmpegError::new(
                ffi::AVERROR_EINVAL,
                format!("renaming segment to output: {e}"),
            )
        })?;
        return Ok(());
    }

    // Write concat list to a temp file next to the output
    let list_path = output.with_extension("concat.txt");
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&list_path).map_err(|e| {
            crate::error::FfmpegError::new(
                ffi::AVERROR_EINVAL,
                format!("creating concat list: {e}"),
            )
        })?;
        for seg in segments {
            let abs = seg.canonicalize().map_err(|e| {
                crate::error::FfmpegError::new(
                    ffi::AVERROR_EINVAL,
                    format!("resolving segment path: {e}"),
                )
            })?;
            writeln!(f, "file '{}'", abs.display()).map_err(|e| {
                crate::error::FfmpegError::new(
                    ffi::AVERROR_EINVAL,
                    format!("writing concat list: {e}"),
                )
            })?;
        }
    }

    let mut in_ctx = InputContext::open_concat(&list_path)?;
    in_ctx.find_stream_info()?;

    let output_str = output.to_str().ok_or_else(|| {
        crate::error::FfmpegError::new(ffi::AVERROR_EINVAL, "output path not valid UTF-8")
    })?;
    let mut out_ctx = OutputContext::create(output_str)?;
    let _ = out_ctx.set_option("movflags", "+faststart");

    let nb_streams = in_ctx.nb_streams();
    for i in 0..nb_streams {
        let stream = in_ctx.stream(i).unwrap();
        out_ctx.add_stream_copy(&stream)?;
    }
    out_ctx.write_header()?;

    let mut packet = Packet::new()?;
    while in_ctx.read_packet(&mut packet)? {
        let pkt_idx = packet.stream_index();
        let in_tb = in_ctx.stream(pkt_idx as u32).unwrap().time_base();
        out_ctx.write_packet_rescaled(&mut packet, pkt_idx, in_tb)?;
    }

    out_ctx.write_trailer()?;

    // Clean up temp list
    let _ = std::fs::remove_file(&list_path);

    Ok(())
}

/// Record a network stream to a transport stream file.
///
/// Replaces: `ffmpeg -reconnect 1 -reconnect_streamed 1 -reconnect_delay_max 30
///            -i <url> -c copy -t <duration> -y <output.ts>`
///
/// `on_progress` is called periodically with the number of packets written.
/// Return `false` from `on_progress` to stop recording early.
pub fn record_stream(
    url: &str,
    output: &Path,
    max_duration_secs: Option<f64>,
    run: Option<&crate::progress::RunContext>,
    on_progress: &mut dyn FnMut(u64) -> bool,
) -> Result<u64> {
    // Set HTTP reconnect options matching the old CLI flags:
    // -reconnect 1 -reconnect_streamed 1 -reconnect_delay_max 30
    let mut in_ctx = InputContext::open_with_options(
        url,
        &[
            ("reconnect", "1"),
            ("reconnect_streamed", "1"),
            ("reconnect_delay_max", "30"),
        ],
    )?;
    in_ctx.find_stream_info()?;

    let output_str = output.to_str().ok_or_else(|| {
        crate::error::FfmpegError::new(ffi::AVERROR_EINVAL, "output path not valid UTF-8")
    })?;
    // Explicitly specify mpegts format — the output path may use a temp extension
    // (e.g. ".ts.tmp") that ffmpeg can't auto-detect.
    let mut out_ctx = OutputContext::create_with_format(output_str, "mpegts")?;

    let nb_streams = in_ctx.nb_streams();
    for i in 0..nb_streams {
        let stream = in_ctx.stream(i).unwrap();
        out_ctx.add_stream_copy(&stream)?;
    }

    out_ctx.write_header()?;

    let mut packet = Packet::new()?;
    let mut packets_written = 0u64;
    let start_time = std::time::Instant::now();

    while in_ctx.read_packet(&mut packet)? {
        crate::progress::check_cancel(run)?;
        if let Some(max_dur) = max_duration_secs
            && start_time.elapsed().as_secs_f64() >= max_dur
        {
            break;
        }

        let pkt_idx = packet.stream_index();
        let in_tb = in_ctx.stream(pkt_idx as u32).unwrap().time_base();
        out_ctx.write_packet_rescaled(&mut packet, pkt_idx, in_tb)?;
        packets_written += 1;

        if packets_written.is_multiple_of(100) && !on_progress(packets_written) {
            break;
        }
    }

    out_ctx.write_trailer()?;
    Ok(packets_written)
}

/// Transcode a recorded TS file to MKV with optional hardware acceleration.
pub fn transcode_to_file(
    input: &Path,
    output: &Path,
    video_encoder: &str,
    audio_encoder: &str,
    audio_bitrate: i64,
    run: Option<&crate::progress::RunContext>,
) -> Result<()> {
    let mut in_ctx = InputContext::open_path(input)?;
    in_ctx.find_stream_info()?;
    let mut out_ctx = create_output(output)?;
    let mut tracks = Tracks::open(
        &mut in_ctx,
        &mut out_ctx,
        video_encoder,
        audio_encoder,
        audio_bitrate,
    )?;
    let mut packet = Packet::new()?;
    while tracks.next_packet(&mut in_ctx, &mut packet)? {
        crate::progress::check_cancel(run)?;
        tracks.transcode(&packet, &mut out_ctx)?;
    }
    tracks.finish(&mut out_ctx)?;
    out_ctx.write_trailer()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generate_test_file() -> tempfile::NamedTempFile {
        let tmp = tempfile::Builder::new()
            .suffix(".mp4")
            .tempfile()
            .expect("create temp file");
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.5:size=160x120:rate=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.5",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
                "-shortest",
                "-y",
            ])
            .arg(tmp.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("ffmpeg");
        assert!(status.success());
        tmp
    }

    #[test]
    fn test_record_from_file_url() {
        let src = generate_test_file();
        let dst = tempfile::Builder::new()
            .suffix(".ts")
            .tempfile()
            .expect("create temp file");

        let url = format!("file:{}", src.path().display());
        let mut progress_called = false;
        let packets = record_stream(&url, dst.path(), None, None, &mut |_| {
            progress_called = true;
            true
        })
        .unwrap();

        assert!(packets > 0, "should have recorded packets");
        assert!(
            dst.path().metadata().unwrap().len() > 0,
            "output file should be non-empty"
        );
    }

    #[test]
    fn test_mkv_output_basic() {
        use crate::codec::encoder::{Encoder, VideoEncoderConfig};

        let dir = tempfile::tempdir().expect("create temp dir");
        let dst = dir.path().join("basic.mkv");

        // Create output first to check global_header requirement
        let mut out_ctx = OutputContext::create(dst.to_str().unwrap()).unwrap();
        let needs_gh = out_ctx.requires_global_header();

        let enc = Encoder::video(VideoEncoderConfig {
            codec_name: "libx264".to_string(),
            width: 160,
            height: 120,
            pixel_format: crate::types::PixelFormat::YUV420P,
            time_base: crate::types::TimeBase::new(1, 25),
            bit_rate: None,
            gop_size: Some(12),
            global_header: needs_gh,
            quality: None,
            hw_frames_ctx: None,
            sample_aspect_ratio: None,
            frame_rate: None,
            color: Default::default(),
            options: Vec::new(),
        })
        .unwrap();

        out_ctx.add_stream_from_encoder(&enc).unwrap();
        out_ctx.write_header().unwrap();
        out_ctx.write_trailer().unwrap();
    }

    #[test]
    fn test_transcode_to_mkv() {
        let src = generate_test_file();
        let dir = tempfile::tempdir().expect("create temp dir");
        let dst = dir.path().join("output.mkv");

        transcode_to_file(src.path(), &dst, "libx264", "aac", 128000, None).unwrap();

        // Verify output
        let mut ctx = InputContext::open_path(&dst).unwrap();
        ctx.find_stream_info().unwrap();
        assert!(ctx.nb_streams() >= 2, "should have video + audio streams");
        assert!(ctx.duration_secs().is_some());
    }

    #[test]
    fn test_record_and_encode_to_mp4() {
        let src = generate_test_file();
        let dir = tempfile::tempdir().expect("create temp dir");
        let dst = dir.path().join("encoded.mp4");

        let url = format!("file:{}", src.path().display());
        let result = record_and_encode(&url, &dst, "libx264", "aac", 128_000, None, None).unwrap();

        assert!(result.packets_written > 0, "should have written packets");
        assert!(result.duration_recorded_secs >= 0.0);

        // Verify output is valid MP4 with video + audio
        let mut ctx = InputContext::open_path(&dst).unwrap();
        ctx.find_stream_info().unwrap();
        assert!(ctx.nb_streams() >= 2, "should have video + audio streams");
        assert!(
            dst.metadata().unwrap().len() > 0,
            "output file should be non-empty"
        );
    }

    #[test]
    fn test_concat_segments() {
        let dir = tempfile::tempdir().expect("create temp dir");

        // Create two small encoded segments
        let src = generate_test_file();
        let seg1 = dir.path().join("seg1.mp4");
        let seg2 = dir.path().join("seg2.mp4");

        let url = format!("file:{}", src.path().display());
        record_and_encode(&url, &seg1, "libx264", "aac", 128_000, None, None).unwrap();
        record_and_encode(&url, &seg2, "libx264", "aac", 128_000, None, None).unwrap();

        // Concatenate
        let output = dir.path().join("combined.mp4");
        concat_segments(&[seg1.as_path(), seg2.as_path()], &output).unwrap();

        // Verify combined output
        let mut ctx = InputContext::open_path(&output).unwrap();
        ctx.find_stream_info().unwrap();
        assert!(ctx.nb_streams() >= 2, "should have video + audio streams");
        assert!(
            output.metadata().unwrap().len() > 0,
            "output file should be non-empty"
        );

        // Segments should have been left in place (caller manages cleanup)
        assert!(seg1.exists());
        assert!(seg2.exists());
    }

    #[test]
    fn test_concat_single_segment_renames() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let src = generate_test_file();
        let seg = dir.path().join("only.mp4");

        let url = format!("file:{}", src.path().display());
        record_and_encode(&url, &seg, "libx264", "aac", 128_000, None, None).unwrap();

        let output = dir.path().join("final.mp4");
        concat_segments(&[seg.as_path()], &output).unwrap();

        // Single segment should have been renamed
        assert!(output.exists());
        assert!(!seg.exists(), "original segment should have been renamed");
    }

    /// Generate a test file whose PTS starts at a large offset (simulating broadcast PTS).
    fn generate_offset_test_file() -> tempfile::NamedTempFile {
        let tmp = tempfile::Builder::new()
            .suffix(".ts")
            .tempfile()
            .expect("create temp file");
        // Use itsoffset to shift PTS by 5 hours (18000s), simulating broadcast timestamps.
        // Output as MPEG-TS which preserves the offset (MP4 would normalize it).
        let status = std::process::Command::new("ffmpeg")
            .args([
                "-itsoffset",
                "18000",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.5:size=160x120:rate=10",
                "-itsoffset",
                "18000",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.5",
                "-c:v",
                "mpeg2video",
                "-c:a",
                "mp2",
                "-f",
                "mpegts",
                "-y",
            ])
            .arg(tmp.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("ffmpeg");
        assert!(status.success());
        tmp
    }

    #[test]
    fn test_record_and_encode_rebases_pts_to_zero() {
        let src = generate_offset_test_file();
        let dir = tempfile::tempdir().expect("create temp dir");
        let dst = dir.path().join("rebased.mp4");

        let url = format!("file:{}", src.path().display());
        let result = record_and_encode(&url, &dst, "libx264", "aac", 128_000, None, None).unwrap();
        assert!(result.packets_written > 0);

        // Probe the output — start time should be near 0, not hours into a broadcast day
        let mut ctx = InputContext::open_path(&dst).unwrap();
        ctx.find_stream_info().unwrap();

        let start_us = ctx.start_time_us().unwrap_or(0);
        let start_secs = start_us as f64 / 1_000_000.0;
        assert!(
            start_secs.abs() < 5.0,
            "output start time should be near 0, got {start_secs}s"
        );

        let duration = ctx.duration_secs().unwrap_or(0.0);
        assert!(
            duration < 10.0,
            "output duration should reflect actual content (~0.5s), got {duration}s"
        );
    }

    #[test]
    fn test_transcode_rebases_pts_to_zero() {
        let src = generate_offset_test_file();
        let dir = tempfile::tempdir().expect("create temp dir");
        let dst = dir.path().join("rebased.mkv");

        transcode_to_file(src.path(), &dst, "libx264", "aac", 128_000, None).unwrap();

        let mut ctx = InputContext::open_path(&dst).unwrap();
        ctx.find_stream_info().unwrap();

        let start_us = ctx.start_time_us().unwrap_or(0);
        let start_secs = start_us as f64 / 1_000_000.0;
        assert!(
            start_secs.abs() < 5.0,
            "output start time should be near 0, got {start_secs}s"
        );

        // Duration should be far less than the 18000s offset we injected.
        // The audio filter graph may add some overhead beyond the ~0.5s source,
        // but it must not reflect the broadcast PTS origin.
        let duration = ctx.duration_secs().unwrap_or(0.0);
        assert!(
            duration < 120.0,
            "output duration should not reflect broadcast PTS offset, got {duration}s"
        );
    }
}
