// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! The parts of the tap board's firmware that need no hardware, so they can be
//! tested on a computer.
//!
//! The board samples the bus every half microsecond. [`Sampler`] turns the
//! samples into edges, [`History`] keeps the newest ones, and [`Tap`] makes
//! frames of them. [`selfcheck`] is a known signal and the judge of how well it
//! was captured.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        clippy::unwrap_used
    )
)]

pub mod command;
mod history;
mod sampler;
pub mod selfcheck;
mod tap;
pub mod web;

pub use history::{History, Reader, write_pin};
pub use sampler::{SAMPLE_NS, Sampler};
pub use tap::Tap;
