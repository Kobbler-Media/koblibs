//! Tells a small overlap in a stream's timestamps from the start of another timeline.

use crate::ffi;

/// A splice or a damaged packet steps a stream back by a few frames; the stream soon passes
/// where it was, so the overlap is absorbed on the spot. Anything longer is a new timeline.
const LONGEST_OVERLAP_SECS: i64 = 1;

pub(crate) fn is_overlap(step_back: i64, time_base: ffi::AVRational) -> bool {
    step_back * i64::from(time_base.num) <= LONGEST_OVERLAP_SECS * i64::from(time_base.den)
}
