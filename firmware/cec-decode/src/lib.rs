// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Turns HDMI-CEC bus edges into frames.
//!
//! Nothing here touches hardware or reads a clock: the caller supplies every
//! time, in nanoseconds. Edges go through [`Deglitcher`], then
//! [`FrameDecoder`], and [`Frame::to_json`] names what a frame says.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        clippy::unwrap_used
    )
)]

mod deglitch;
mod describe;
mod frame;
mod pin;
mod tables;

pub use deglitch::Deglitcher;
pub use frame::{Frame, FrameDecoder};
pub use pin::{PinClock, PinError, PinEvent, PinTrace, PinWriter};

/// The bus changing level, or a report of the level it is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub at_ns: u64,
    pub high: bool,
}
