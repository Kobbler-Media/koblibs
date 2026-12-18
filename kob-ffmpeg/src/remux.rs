//! Zero-copy remux operations.
//!
//! Remuxing copies packets between containers without re-encoding,
//! used for debrid streaming (fMP4 output) and format conversion.

use std::collections::VecDeque;
use std::path::Path;

use crate::audio::{AudioGraphState, EncodedAudioWriter};
use crate::codec::decoder::{DecodeResult, Decoder};
use crate::codec::encoder::{AudioEncoderConfig, Encoder};
use crate::filter::graph::FilterGraph;
use crate::format::input::{InputContext, MediaType};
use crate::format::output::{ByteSink, OutputContext};
use crate::frame::Frame;
use crate::packet::Packet;
use crate::{Result, ffi};

/// Remux a file to a different container format.
///
/// This copies all streams without re-encoding — only the container changes.
pub fn remux(input: &Path, output: &Path, run: Option<&crate::progress::RunContext>) -> Result<()> {
    let mut in_ctx = InputContext::open_path(input)?;
    in_ctx.find_stream_info()?;

    let output_str = output.to_str().ok_or_else(|| {
        crate::error::FfmpegError::new(ffi::AVERROR_EINVAL, "output path not valid UTF-8")
    })?;
    let mut out_ctx = OutputContext::create(output_str)?;

    // Map all streams
    let mut stream_map = Vec::new();
    for i in 0..in_ctx.nb_streams() {
        let stream = in_ctx.stream(i).unwrap();
        let out_idx = out_ctx.add_stream_copy(&stream)?;
        stream_map.push(out_idx);
    }

    out_ctx.write_header()?;

    let mut packet = Packet::new()?;
    while in_ctx.read_packet(&mut packet)? {
        crate::progress::check_cancel(run)?;
        let in_stream_idx = packet.stream_index();
        if in_stream_idx >= 0 && (in_stream_idx as usize) < stream_map.len() {
            let out_stream_idx = stream_map[in_stream_idx as usize];
            let in_tb = in_ctx.stream(in_stream_idx as u32).unwrap().time_base();
            out_ctx.write_packet_rescaled(&mut packet, out_stream_idx, in_tb)?;
        }
    }

    out_ctx.write_trailer()?;
    Ok(())
}

/// A chapter for [`remux_with`], in milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct ChapterMark {
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
}

/// What [`remux_with`] does besides copying every stream.
#[derive(Debug, Default)]
pub struct RemuxOptions<'a> {
    /// Muxer name (`"mp3"`, `"ipod"`, ...); `None` picks it from the output's extension.
    pub format: Option<&'a str>,
    /// Muxer options, e.g. `("movflags", "+faststart")` or `("write_xing", "1")`.
    pub muxer_options: &'a [(&'a str, &'a str)],
    /// Carry the input's container tags, and each stream's tags and disposition, across.
    pub copy_tags: bool,
    /// Container tags to set, after any copied ones.
    pub tags: &'a [(&'a str, &'a str)],
    pub chapters: &'a [ChapterMark],
}

/// Remux `input` into `output`, copying every stream without re-encoding.
///
/// Replaces, for example:
/// `ffmpeg -i in.mp3 -c copy -write_xing 1 -f mp3 out.mp3` (tags copied), and
/// `ffmpeg -f aac -i book.aac -f ffmetadata -i meta -map 0:a -map_metadata 1 -map_chapters 1
/// -c copy -movflags +faststart -f ipod out.m4b` (tags and chapters given).
pub fn remux_with(
    input: &Path,
    output: &Path,
    options: &RemuxOptions<'_>,
    run: Option<&crate::progress::RunContext>,
) -> Result<()> {
    let mut in_ctx = InputContext::open_path(input)?;
    in_ctx.find_stream_info()?;

    let output_str = output.to_str().ok_or_else(|| {
        crate::error::FfmpegError::new(ffi::AVERROR_EINVAL, "output path not valid UTF-8")
    })?;
    let mut out_ctx = match options.format {
        Some(format) => OutputContext::create_with_format(output_str, format)?,
        None => OutputContext::create(output_str)?,
    };

    let mut stream_map = Vec::new();
    // A cover's one packet carries no timestamps, which `write_packet_rescaled` skips.
    let mut attached_pic = Vec::new();
    for i in 0..in_ctx.nb_streams() {
        let stream = in_ctx.stream(i).unwrap();
        let out_idx = out_ctx.add_stream_copy(&stream)?;
        if options.copy_tags {
            out_ctx.copy_stream_tags_from(out_idx, &stream)?;
        }
        stream_map.push(out_idx);
        attached_pic.push(stream.disposition() & ffi::AV_DISPOSITION_ATTACHED_PIC as i32 != 0);
    }
    if options.copy_tags {
        out_ctx.copy_tags_from(&in_ctx)?;
    }
    for (key, value) in options.tags {
        out_ctx.set_tag(key, value)?;
    }
    let millis = ffi::AVRational { num: 1, den: 1000 };
    for (id, chapter) in options.chapters.iter().enumerate() {
        out_ctx.add_chapter(
            id as i64,
            millis,
            chapter.start_ms,
            chapter.end_ms,
            &chapter.title,
        )?;
    }
    for (key, value) in options.muxer_options {
        out_ctx.set_option(key, value)?;
    }

    out_ctx.write_header()?;

    let mut packet = Packet::new()?;
    while in_ctx.read_packet(&mut packet)? {
        crate::progress::check_cancel(run)?;
        let idx = packet.stream_index();
        if idx < 0 || idx as usize >= stream_map.len() {
            continue;
        }
        let out_idx = stream_map[idx as usize];
        if attached_pic[idx as usize] {
            unsafe { (*packet.as_mut_ptr()).stream_index = out_idx };
            out_ctx.write_packet_interleaved(&mut packet)?;
        } else {
            let in_tb = in_ctx.stream(idx as u32).unwrap().time_base();
            out_ctx.write_packet_rescaled(&mut packet, out_idx, in_tb)?;
        }
    }

    out_ctx.write_trailer()?;
    Ok(())
}

/// Remux with fragmented MP4 output (for streaming).
///
/// Replaces: `ffmpeg -i pipe:0 -c:v copy -c:a aac -f mp4 -movflags frag_keyframe+empty_moov pipe:1`
pub fn remux_to_fragmented_mp4(
    input: &Path,
    output: &Path,
    run: Option<&crate::progress::RunContext>,
) -> Result<()> {
    let mut in_ctx = InputContext::open_path(input)?;
    in_ctx.find_stream_info()?;

    let output_str = output.to_str().ok_or_else(|| {
        crate::error::FfmpegError::new(ffi::AVERROR_EINVAL, "output path not valid UTF-8")
    })?;
    let mut out_ctx = OutputContext::create_with_format(output_str, "mp4")?;

    let mut stream_map = Vec::new();
    for i in 0..in_ctx.nb_streams() {
        let stream = in_ctx.stream(i).unwrap();
        let out_idx = out_ctx.add_stream_copy(&stream)?;
        stream_map.push(out_idx);
    }

    // TrueHD's moov needs its first packet: without delay_moov the header is refused.
    out_ctx.set_option("movflags", "frag_keyframe+empty_moov+delay_moov")?;
    out_ctx.write_header()?;

    let mut packet = Packet::new()?;
    while in_ctx.read_packet(&mut packet)? {
        crate::progress::check_cancel(run)?;
        let idx = packet.stream_index();
        if idx >= 0 && (idx as usize) < stream_map.len() {
            let in_tb = in_ctx.stream(idx as u32).unwrap().time_base();
            out_ctx.write_packet_rescaled(&mut packet, stream_map[idx as usize], in_tb)?;
        }
    }

    out_ctx.write_trailer()?;
    Ok(())
}

/// Bitrate of the AAC track [`remux_to_fmp4_stream`] writes: per channel, with a floor
/// for mono and stereo.
const STREAM_AAC_BITRATE_PER_CHANNEL: i64 = 64_000;
const STREAM_AAC_MIN_BITRATE: i64 = 192_000;

/// Remux for a browser, streamed: the best video stream copied, one audio stream
/// re-encoded to AAC in its own channel layout (5.1 stays 5.1), out as fragmented MP4
/// that plays as it arrives. Muxed bytes go to `sink` as they are written; a sink that
/// blocks slows the remux to the reader's pace, and one that returns `false` stops it
/// with an error.
///
/// `audio_stream` picks the audio stream by index; `None`, or an index that is not audio,
/// takes the best one. A source with no audio is sent as video alone.
///
/// `audio_encoder` names the AAC encoder (`"libfdk_aac"`, or the native `"aac"`). Where
/// it does not take the source's layout, the track gets the nearest it does: libfdk_aac
/// writes 5.1(side) as 5.1.
///
/// Replaces: `ffmpeg -i IN -map 0:v:0 -map 0:<audio> -c:v copy -c:a aac -f mp4
/// -movflags frag_keyframe+empty_moov pipe:1`
pub fn remux_to_fmp4_stream(
    mut in_ctx: InputContext,
    audio_stream: Option<u32>,
    audio_encoder: &str,
    sink: ByteSink,
    run: Option<&crate::progress::RunContext>,
) -> Result<()> {
    in_ctx.find_stream_info()?;
    let video_idx = in_ctx.find_best_stream(MediaType::Video).ok_or_else(|| {
        crate::error::FfmpegError::new(ffi::AVERROR_STREAM_NOT_FOUND, "no video stream")
    })?;
    let audio_idx = in_ctx
        .validate_stream_type(audio_stream, MediaType::Audio)
        .or_else(|| in_ctx.find_best_stream(MediaType::Audio));
    let mut keep = vec![video_idx];
    keep.extend(audio_idx);
    in_ctx.discard_all_except(&keep);

    let mut out_ctx = OutputContext::create_to_sink("mp4", sink)?;
    let video_out = {
        let stream = in_ctx.stream(video_idx).unwrap();
        let out_idx = out_ctx.add_stream_copy(&stream)?;
        out_ctx.copy_stream_metadata_from(out_idx, &stream)?;
        out_idx
    };

    // Packets of other streams read while finding the audio's sample rate, and the
    // audio frames decoded doing it: both written once the header is.
    let mut held_packets: VecDeque<Packet> = VecDeque::new();
    let mut held_frames: VecDeque<Frame> = VecDeque::new();
    let mut aac = match audio_idx {
        Some(idx) => Some(AacTrack::open(
            &mut in_ctx,
            idx,
            audio_encoder,
            &mut out_ctx,
            &mut held_packets,
            &mut held_frames,
        )?),
        None => None,
    };

    out_ctx.set_option("movflags", "frag_keyframe+empty_moov")?;
    out_ctx.write_header()?;
    if let Some(aac) = aac.as_mut() {
        aac.start(&out_ctx);
    }

    let video_tb = in_ctx.stream(video_idx).unwrap().time_base();
    let write_video = |packet: &mut Packet, out_ctx: &mut OutputContext| {
        out_ctx.write_packet_rescaled(packet, video_out, video_tb)
    };

    if let Some(aac) = aac.as_mut() {
        while let Some(mut frame) = held_frames.pop_front() {
            aac.encode(&mut frame, &mut out_ctx)?;
        }
    }
    while let Some(mut packet) = held_packets.pop_front() {
        if packet.stream_index() == video_idx as i32 {
            write_video(&mut packet, &mut out_ctx)?;
        } else if let Some(aac) = aac.as_mut()
            && Some(packet.stream_index() as u32) == audio_idx
        {
            aac.decode(&packet, &mut out_ctx)?;
        }
    }

    let mut packet = Packet::new()?;
    while in_ctx.read_packet(&mut packet)? {
        crate::progress::check_cancel(run)?;
        if packet.stream_index() == video_idx as i32 {
            write_video(&mut packet, &mut out_ctx)?;
        } else if let Some(aac) = aac.as_mut()
            && Some(packet.stream_index() as u32) == audio_idx
        {
            aac.decode(&packet, &mut out_ctx)?;
        }
    }

    if let Some(aac) = aac.as_mut() {
        aac.finish(&mut out_ctx)?;
    }
    out_ctx.write_trailer()?;
    Ok(())
}

/// One audio stream decoded and encoded as AAC (by the named encoder) into an output stream, in the stream's own
/// channel layout or the nearest one the encoder takes. The filter graph is built from the first decoded frame, not the container's
/// claims, and rebuilt when the frames change shape: AC3 commonly declares 5.1 and opens
/// with stereo frames.
struct AacTrack {
    dec: Decoder,
    enc: Encoder,
    filter: Option<FilterGraph>,
    filter_state: Option<AudioGraphState>,
    filter_desc: String,
    in_tb: ffi::AVRational,
    out_idx: i32,
    writer: Option<EncodedAudioWriter>,
    /// Kept between packets; out of the struct while a frame is being encoded.
    frame: Option<Frame>,
    filtered: Frame,
    packet: Packet,
}

impl AacTrack {
    fn open(
        in_ctx: &mut InputContext,
        idx: u32,
        codec_name: &str,
        out_ctx: &mut OutputContext,
        held_packets: &mut VecDeque<Packet>,
        held_frames: &mut VecDeque<Frame>,
    ) -> Result<Self> {
        let (mut dec, in_tb, declared) = {
            let stream = in_ctx.stream(idx).unwrap();
            (
                stream.decoder()?,
                stream.time_base(),
                stream.channel_layout(),
            )
        };
        let sample_rate = crate::audio::probe_audio_sample_rate(
            in_ctx,
            idx,
            &mut dec,
            held_packets,
            held_frames,
        )?;
        // A stream whose container gives no layout (LATM AAC in MPEG-TS) has one in the
        // frames decoded while finding its rate.
        let source = match held_frames.front() {
            Some(frame) if declared.channels() <= 0 => {
                crate::types::ChannelLayout::from_raw(unsafe { (*frame.as_ptr()).ch_layout })
            }
            _ => declared,
        };
        let layout = crate::codec::encoder::audio_layout_for(codec_name, &source)?;
        let bit_rate =
            (STREAM_AAC_BITRATE_PER_CHANNEL * layout.channels() as i64).max(STREAM_AAC_MIN_BITRATE);
        let sample_format = crate::codec::encoder::default_audio_sample_format(codec_name)?;
        let enc = Encoder::audio(AudioEncoderConfig {
            codec_name: codec_name.to_string(),
            sample_rate,
            channel_layout: layout.clone(),
            sample_format,
            bit_rate: Some(bit_rate),
            time_base: crate::types::TimeBase::new(1, sample_rate),
            global_header: out_ctx.requires_global_header(),
        })?;
        let filter_desc = format!(
            "aformat=sample_fmts={}:sample_rates={}:channel_layouts={},asetnsamples=n={}:p=0",
            sample_format.name(),
            sample_rate,
            layout.describe(),
            enc.frame_size().max(1024),
        );
        let out_idx = out_ctx.add_stream_from_encoder(&enc)?;
        out_ctx.copy_stream_metadata_from(out_idx, &in_ctx.stream(idx).unwrap())?;
        Ok(Self {
            dec,
            enc,
            filter: None,
            filter_state: None,
            filter_desc,
            in_tb,
            out_idx,
            writer: None,
            frame: Some(Frame::new()?),
            filtered: Frame::new()?,
            packet: Packet::new()?,
        })
    }

    /// After the header is written: the muxer may have changed the stream's time base.
    fn start(&mut self, out_ctx: &OutputContext) {
        let out_tb = unsafe {
            ffi::kff_stream_time_base(
                *ffi::kff_fmt_streams(out_ctx.as_ptr()).add(self.out_idx as usize),
            )
        };
        self.writer = Some(EncodedAudioWriter::new(
            self.out_idx,
            self.enc.time_base(),
            out_tb,
        ));
    }

    fn decode(&mut self, packet: &Packet, out_ctx: &mut OutputContext) -> Result<()> {
        self.dec.send_packet(packet)?;
        self.drain_decoder(out_ctx)
    }

    fn drain_decoder(&mut self, out_ctx: &mut OutputContext) -> Result<()> {
        let mut frame = match self.frame.take() {
            Some(frame) => frame,
            None => Frame::new()?,
        };
        let result = loop {
            match self.dec.receive_frame(&mut frame) {
                Ok(DecodeResult::Frame) => {
                    if let Err(e) = self.encode(&mut frame, out_ctx) {
                        break Err(e);
                    }
                }
                Ok(DecodeResult::NeedsInput | DecodeResult::Eof) => break Ok(()),
                Err(e) => break Err(e),
            }
        };
        self.frame = Some(frame);
        result
    }

    fn encode(&mut self, frame: &mut Frame, out_ctx: &mut OutputContext) -> Result<()> {
        let writer = self
            .writer
            .as_ref()
            .expect("start() runs before any audio is encoded");
        if AudioGraphState::needs_rebuild(&self.filter_state, frame) {
            if let Some(filter) = self.filter.as_mut() {
                filter.push_eof()?;
                writer.encode_filtered(
                    &mut self.enc,
                    filter,
                    &mut self.filtered,
                    out_ctx,
                    &mut self.packet,
                )?;
            }
            AudioGraphState::rebuild_filter_graph(
                &mut self.filter,
                &mut self.filter_state,
                frame,
                self.in_tb,
                &self.filter_desc,
            )?;
        }
        let filter = self.filter.as_mut().expect("built above");
        filter.push_frame(frame)?;
        writer.encode_filtered(
            &mut self.enc,
            filter,
            &mut self.filtered,
            out_ctx,
            &mut self.packet,
        )
    }

    fn finish(&mut self, out_ctx: &mut OutputContext) -> Result<()> {
        self.dec.send_eof()?;
        self.drain_decoder(out_ctx)?;
        let writer = self.writer.as_ref().expect("start() runs before finish()");
        if let Some(filter) = self.filter.as_mut() {
            filter.push_eof()?;
            writer.encode_filtered(
                &mut self.enc,
                filter,
                &mut self.filtered,
                out_ctx,
                &mut self.packet,
            )?;
        }
        self.enc.send_eof()?;
        writer.drain(&mut self.enc, out_ctx, &mut self.packet)
    }
}
