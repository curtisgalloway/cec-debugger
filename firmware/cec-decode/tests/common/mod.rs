// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Invented bus traffic with nominal CEC timing.

#![allow(dead_code)]

use cec_decode::{Edge, Frame, FrameDecoder};

pub const US: u64 = 1_000;
pub const MS: u64 = 1_000_000;

/// A low time and the time to the next falling edge.
pub type Pulse = (u64, u64);

pub const START: Pulse = (3_700 * US, 4_500 * US);
pub const ONE: Pulse = (600 * US, 2_400 * US);
pub const ZERO: Pulse = (1_500 * US, 2_400 * US);

pub fn bit(one: bool) -> Pulse {
    if one { ONE } else { ZERO }
}

/// The pulses of one frame. `ack` false leaves a directed frame unacknowledged,
/// or has a broadcast refused.
pub fn pulses(bytes: &[u8], ack: bool) -> Vec<Pulse> {
    let broadcast = bytes.first().is_some_and(|b| b & 0xf == 0xf);
    let mut out = vec![START];
    for (i, byte) in bytes.iter().enumerate() {
        out.extend((0..8).rev().map(|n| bit(byte >> n & 1 != 0)));
        out.push(bit(i + 1 == bytes.len()));
        out.push(bit(ack == broadcast));
    }
    out
}

/// The edges of a run of pulses, the first falling at `from_ns`.
pub fn edges(pulses: &[Pulse], from_ns: u64) -> Vec<Edge> {
    let mut now = from_ns;
    let mut out = Vec::new();
    for &(low, period) in pulses {
        out.push(Edge {
            at_ns: now,
            high: false,
        });
        out.push(Edge {
            at_ns: now + low,
            high: true,
        });
        now += period;
    }
    out
}

pub fn synth(bytes: &[u8], ack: bool) -> Vec<Edge> {
    edges(&pulses(bytes, ack), MS)
}

/// Every frame the decoder finds, including one left unfinished at the end.
pub fn decode(edges: &[Edge]) -> Vec<Frame> {
    let mut decoder = FrameDecoder::new();
    let mut out: Vec<Frame> = edges.iter().filter_map(|&e| decoder.feed(e)).collect();
    out.extend(decoder.poll(u64::MAX));
    out
}
