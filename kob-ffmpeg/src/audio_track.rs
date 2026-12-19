//! One audio stream of an output, transcoded from decode to mux.

use std::collections::VecDeque;

use crate::audio::{AudioGraphState, EncodedAudioWriter};
use crate::codec::decoder::{DecodeResult, Decoder};
use crate::codec::encoder::{AudioEncoderConfig, Encoder};
use crate::filter::graph::FilterGraph;
use crate::format::input::InputContext;
use crate::format::output::OutputContext;
use crate::frame::Frame;
use crate::packet::Packet;
use crate::{Result, ffi};

const BITRATE_PER_CHANNEL: i64 = 64_000;
const MIN_BITRATE: i64 = 192_000;

pub(crate) enum TrackFormat {
    /// The source's channel layout or the nearest the encoder takes, at a bitrate per
    /// channel with a floor for mono and stereo.
    LikeSource,
    Stereo {
        bit_rate: i64,
    },
}

/// One audio stream decoded and encoded into an output stream. The filter graph is built
/// from the first decoded frame, not the container's claims, and rebuilt when the frames
/// change shape: AC3 commonly declares 5.1 and opens with stereo frames.
pub(crate) struct AudioTrack {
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

impl AudioTrack {
    pub(crate) fn open(
        in_ctx: &mut InputContext,
        idx: u32,
        codec_name: &str,
        format: TrackFormat,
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
        let (layout, bit_rate) = match format {
            TrackFormat::Stereo { bit_rate } => (crate::types::ChannelLayout::stereo(), bit_rate),
            TrackFormat::LikeSource => {
                // A stream whose container gives no layout (LATM AAC in MPEG-TS) has one in
                // the frames decoded while finding its rate.
                let source = match held_frames.front() {
                    Some(frame) if declared.channels() <= 0 => {
                        crate::types::ChannelLayout::from_raw(unsafe {
                            (*frame.as_ptr()).ch_layout
                        })
                    }
                    _ => declared,
                };
                let layout = crate::codec::encoder::audio_layout_for(codec_name, &source)?;
                let bit_rate = BITRATE_PER_CHANNEL * layout.channels() as i64;
                (layout, bit_rate.max(MIN_BITRATE))
            }
        };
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
    pub(crate) fn start(&mut self, out_ctx: &OutputContext) {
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

    pub(crate) fn decode(&mut self, packet: &Packet, out_ctx: &mut OutputContext) -> Result<()> {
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

    pub(crate) fn encode(&mut self, frame: &mut Frame, out_ctx: &mut OutputContext) -> Result<()> {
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

    pub(crate) fn finish(&mut self, out_ctx: &mut OutputContext) -> Result<()> {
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
