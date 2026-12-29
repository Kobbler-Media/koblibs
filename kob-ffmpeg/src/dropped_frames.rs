//! Finds video that lost frames before it was encoded: a 24 fps picture captured at 30 fps,
//! where two of every five frames are held over and the picture then skips one.
//!
//! The timestamps of such a file are perfect, so only the pictures give it away. A clean
//! 24-in-30 pulldown holds one frame in five and skips none, and animation drawn on twos
//! holds frames without a steady five-frame rhythm, so neither is mistaken for it.

use std::path::Path;

use crate::codec::decoder::DecodeResult;
use crate::format::input::{InputContext, MediaType};
use crate::frame::Frame;
use crate::packet::Packet;
use crate::progress::RunContext;
use crate::scale::Scaler;
use crate::{Result, ffi};

const CAPTURE_RATES: std::ops::RangeInclusive<f64> = 29.0..=31.0;

const WINDOW_STARTS: [f64; 4] = [0.15, 0.35, 0.55, 0.75];
const WINDOW_SHARE: f64 = 0.2;
const MAX_WINDOW_SECS: f64 = 45.0;

const COMPARE_WIDTH: i32 = 480;

const CYCLE: usize = 5;
/// Mean luma change below which a cycle is too still to judge.
const MIN_MOTION: f64 = 0.4;
/// A frame that changes less than this share of the cycle's motion is held over.
const HELD_SHARE: f64 = 0.15;
/// One change this many times the next largest is a cut, not motion.
const CUT_RATIO: f64 = 4.0;
/// A skipped frame moves the picture about twice as far as its neighbours.
const SKIP_RATIO: f64 = 1.3;

const MIN_JUDGED: u32 = 20;
/// Damaged captures measure 0.4 to 0.65 in most windows and clean video under 0.1. Damaged
/// cartoons that rarely move fall in between, and pass.
const LOSSY_SHARE: f64 = 0.25;
const MIN_LOSSY_WINDOWS: usize = 2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DroppedFrames {
    /// Five-frame cycles with enough motion to judge.
    pub judged: u32,
    /// Those that hold two frames and skip one, in step with the cycle after.
    pub skipping: u32,
    /// Sampled windows where that is the usual rhythm rather than a passing one.
    pub lossy_windows: usize,
}

impl DroppedFrames {
    pub fn share(&self) -> f64 {
        f64::from(self.skipping) / f64::from(self.judged.max(1))
    }

    pub fn is_lossy(&self) -> bool {
        self.lossy_windows >= MIN_LOSSY_WINDOWS
    }

    fn add_window(&mut self, changes: &[f64]) {
        let cycles: Vec<Option<Rhythm>> = changes
            .as_chunks::<CYCLE>()
            .0
            .iter()
            .map(Rhythm::of)
            .collect();
        let (mut judged, mut skipping) = (0, 0);
        for pair in cycles.windows(2) {
            let [Some(a), Some(b)] = pair else { continue };
            judged += 1;
            if a == b && matches!(a, Rhythm::Skipping { .. }) {
                skipping += 1;
            }
        }
        self.judged += judged;
        self.skipping += skipping;
        if judged >= MIN_JUDGED && f64::from(skipping) >= f64::from(judged) * LOSSY_SHARE {
            self.lossy_windows += 1;
        }
    }
}

#[derive(PartialEq)]
enum Rhythm {
    Skipping { held: [bool; CYCLE], skip: usize },
    Other,
}

impl Rhythm {
    /// `None` for a cycle that is too still, or has a cut in it.
    fn of(changes: &[f64; CYCLE]) -> Option<Self> {
        let mut order: [usize; CYCLE] = std::array::from_fn(|i| i);
        order.sort_by(|&a, &b| changes[b].total_cmp(&changes[a]));
        let ranked = order.map(|i| changes[i]);
        if ranked[1] < MIN_MOTION || ranked[0] > ranked[1] * CUT_RATIO {
            return None;
        }
        let held = changes.map(|c| c < ranked[1] * HELD_SHARE);
        let two_held = held.iter().filter(|&&h| h).count() == 2;
        let adjacent = (0..CYCLE).any(|i| held[i] && held[(i + 1) % CYCLE]);
        let skips = ranked[0] >= SKIP_RATIO * (ranked[1] + ranked[2]) / 2.0;
        Some(if two_held && !adjacent && skips {
            Self::Skipping {
                held,
                skip: order[0],
            }
        } else {
            Self::Other
        })
    }
}

/// Samples four stretches of the file. Only 30 and 60 fps video is decoded; anything else, or a
/// file with no known duration, comes back with nothing judged.
pub fn detect_dropped_frames(path: &Path, run: Option<&RunContext>) -> Result<DroppedFrames> {
    crate::init();
    let mut found = DroppedFrames::default();
    let mut ctx = InputContext::open_path(path)?;
    ctx.find_stream_info()?;
    let Some(video) = ctx.find_best_stream(MediaType::Video) else {
        return Ok(found);
    };
    let Some(duration) = ctx.duration_secs() else {
        return Ok(found);
    };
    let stream = ctx.stream(video).expect("best stream exists");
    let rate = stream.avg_frame_rate();
    let fps = f64::from(rate.num) / f64::from(rate.den.max(1));
    // A 30 fps capture saved at 60 shows every picture twice.
    let Some(every) = [1, 2]
        .into_iter()
        .find(|&n| CAPTURE_RATES.contains(&(fps / f64::from(n))))
    else {
        return Ok(found);
    };

    let time_base = stream.time_base_native();
    let mut decoder = stream.decoder_with_threads(0)?;
    ctx.discard_all_except(&[video]);
    let origin = ctx.start_time_us().unwrap_or(0);
    let frames = ((duration * WINDOW_SHARE).min(MAX_WINDOW_SECS) * fps / f64::from(every)) as usize;
    let mut packet = Packet::new()?;
    let mut frame = Frame::new()?;

    for start in WINDOW_STARTS {
        let at = origin + (duration * start * f64::from(ffi::AV_TIME_BASE)) as i64;
        ctx.seek(-1, at, ffi::AVSEEK_FLAG_BACKWARD as i32)?;
        decoder.flush();
        // The seek lands on a keyframe, which can be far enough back to be in the last window.
        let first_pts = time_base.from_seconds(at as f64 / f64::from(ffi::AV_TIME_BASE));
        let mut changes = LumaChanges::default();
        let mut decoded = 0u32;
        'window: while changes.values.len() < frames && ctx.read_packet(&mut packet)? {
            crate::progress::check_cancel(run)?;
            if packet.stream_index() != video as i32 {
                continue;
            }
            decoder.send_packet(&packet)?;
            loop {
                match decoder.receive_frame(&mut frame)? {
                    DecodeResult::Frame if frame.pts() < first_pts => {}
                    DecodeResult::Frame => {
                        if decoded.is_multiple_of(every) {
                            changes.push(&frame)?;
                        }
                        decoded += 1;
                    }
                    DecodeResult::NeedsInput => break,
                    DecodeResult::Eof => break 'window,
                }
            }
        }
        found.add_window(&changes.values);
    }
    Ok(found)
}

/// Mean absolute luma change from each frame to the next, on a reduced picture so that
/// encoder noise in a held frame averages out.
#[derive(Default)]
struct LumaChanges {
    scaler: Option<((i32, i32, i32), Scaler)>,
    previous: Vec<u8>,
    values: Vec<f64>,
}

impl LumaChanges {
    fn push(&mut self, frame: &Frame) -> Result<()> {
        let key = (frame.width(), frame.height(), frame.format());
        if self.scaler.as_ref().is_none_or(|(k, _)| *k != key) {
            let height = crate::jpeg::even_height_for(COMPARE_WIDTH, key.0, key.1).max(2);
            let scaler = Scaler::bilinear(
                key.0,
                key.1,
                key.2 as ffi::AVPixelFormat,
                COMPARE_WIDTH,
                height,
                ffi::AV_PIX_FMT_GRAY8,
            )?;
            self.scaler = Some((key, scaler));
        }
        let (_, scaler) = self.scaler.as_ref().expect("scaler built above");
        let mut small = Frame::new()?;
        scaler.scale_frame(frame, &mut small)?;
        let luma = gray_pixels(&small);
        if luma.len() == self.previous.len() {
            let total: u64 = luma
                .iter()
                .zip(&self.previous)
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            self.values.push(total as f64 / luma.len() as f64);
        }
        self.previous = luma;
        Ok(())
    }
}

fn gray_pixels(frame: &Frame) -> Vec<u8> {
    let (width, height) = (frame.width() as usize, frame.height() as usize);
    let stride = frame.linesize(0) as usize;
    let Some(data) = frame.data_ptr(0) else {
        return Vec::new();
    };
    (0..height)
        .flat_map(|y| unsafe { std::slice::from_raw_parts(data.add(y * stride), width) })
        .copied()
        .collect()
}
