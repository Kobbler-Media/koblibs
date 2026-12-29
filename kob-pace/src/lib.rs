//! One pace per outside service, shared by everything in a process that asks it. Keeps requests
//! apart or within a quota, and leaves a service alone for as long as it says when it answers 429.

mod pace;
mod rate;
mod send;

pub use pace::{Pace, Paused, retry_after};
pub use rate::Rate;
pub use send::{SendError, host, rate_for};
