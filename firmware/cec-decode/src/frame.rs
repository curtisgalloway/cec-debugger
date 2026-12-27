// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Turns clean edges into frames.

use std::ops::RangeInclusive;

use crate::Edge;
use crate::deglitch::GLITCH_NS;

const START_LOW_NS: RangeInclusive<u64> = 3_000_000..=4_250_000;
pub(crate) const START_PERIOD_MAX_NS: u64 = 5_100_000;
const DATA_LOW_MAX_NS: u64 = 2_400_000;
pub(crate) const DATA_PERIOD_MAX_NS: u64 = 3_100_000;
/// A data bit with a shorter low time than this is a 1.
const ONE_BELOW_NS: u64 = 950_000;
/// The longest CEC message. Noise cannot grow a frame past it.
const MAX_BYTES: usize = 16;

/// One CEC frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The time of the edge that ended the last whole byte.
    pub at_ns: u64,
    pub bytes: Vec<u8>,
    /// The last byte was acknowledged; for a broadcast, nobody refused it.
    pub ack: bool,
    /// False when the frame broke off before its last byte.
    pub complete: bool,
}

/// The frame being read.
#[derive(Debug)]
struct Open {
    frame: Frame,
    bits: u8,    // bits of the current byte so far
    value: u8,   // its data bits
    eom: bool,   // its end-of-message bit
    start: bool, // the newest pulse is the start bit
}

impl Open {
    fn new() -> Self {
        Self {
            frame: Frame {
                at_ns: 0,
                bytes: Vec::new(),
                ack: false,
                complete: false,
            },
            bits: 0,
            value: 0,
            eom: false,
            start: true,
        }
    }

    /// The longest time from the newest falling edge to the next one.
    fn period_max_ns(&self) -> u64 {
        if self.start {
            START_PERIOD_MAX_NS
        } else {
            DATA_PERIOD_MAX_NS
        }
    }
}

/// Turns edges, already free of glitches, into frames.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    level: Option<bool>,
    fell: Option<u64>, // the newest falling edge
    open: Option<Open>,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes one edge; returns the frame it completed or broke off. Repeated
    /// levels are ignored.
    pub fn feed(&mut self, edge: Edge) -> Option<Frame> {
        if self.level == Some(edge.high) {
            return None;
        }
        self.level = Some(edge.high);
        if edge.high {
            self.rose(edge.at_ns)
        } else {
            self.falling(edge.at_ns)
        }
    }

    /// Abandons a frame that has gone quiet. `now_ns` must not be later than
    /// an edge still to come, give or take the glitch filter's delay.
    pub fn poll(&mut self, now_ns: u64) -> Option<Frame> {
        let quiet = now_ns.checked_sub(self.fell?)?;
        let limit = self.open.as_ref()?.period_max_ns();
        if quiet <= limit.saturating_add(GLITCH_NS) {
            return None;
        }
        self.abandon()
    }

    /// Edges were lost: abandons the frame and waits for a start bit.
    pub fn lost(&mut self) -> Option<Frame> {
        self.level = None;
        self.fell = None;
        self.abandon()
    }

    fn falling(&mut self, at_ns: u64) -> Option<Frame> {
        let previous = self.fell.replace(at_ns)?;
        let limit = self.open.as_ref()?.period_max_ns();
        match at_ns.checked_sub(previous) {
            Some(period) if period <= limit => None,
            _ => self.abandon(),
        }
    }

    /// A rising edge ends a low time, which says what the pulse was.
    fn rose(&mut self, at_ns: u64) -> Option<Frame> {
        let Some(low) = at_ns.checked_sub(self.fell?) else {
            return self.abandon();
        };
        if START_LOW_NS.contains(&low) {
            let broken = self.abandon();
            self.open = Some(Open::new());
            return broken;
        }
        if low > DATA_LOW_MAX_NS {
            return self.abandon();
        }
        let one = low < ONE_BELOW_NS;
        let open = self.open.as_mut()?;
        if open.frame.bytes.len() >= MAX_BYTES {
            return self.abandon();
        }
        open.start = false;
        match open.bits {
            0..=7 => open.value = open.value << 1 | u8::from(one),
            8 => open.eom = one,
            _ => {
                let frame = &mut open.frame;
                frame.bytes.push(open.value);
                frame.at_ns = at_ns;
                // An acknowledge is a 0, except on a broadcast, where a 0
                // refuses the message.
                let broadcast = frame.bytes.first().is_some_and(|b| b & 0xf == 0xf);
                frame.ack = one == broadcast;
                open.bits = 0;
                if !open.eom {
                    return None;
                }
                frame.complete = true;
                return self.open.take().map(|open| open.frame);
            }
        }
        open.bits = open.bits.saturating_add(1);
        None
    }

    /// Ends the frame here. One without a whole byte is not worth reporting.
    fn abandon(&mut self) -> Option<Frame> {
        self.open
            .take()
            .map(|open| open.frame)
            .filter(|frame| !frame.bytes.is_empty())
    }
}
