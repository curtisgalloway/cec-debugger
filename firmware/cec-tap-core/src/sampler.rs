// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Samples to edges.

use cec_decode::{Edge, PinEvent};

/// The time between two samples of the bus.
pub const SAMPLE_NS: u64 = 500;

/// Turns chunks of samples into edges, and notices when chunks are missing.
///
/// Edge times come from counting samples, so a chunk handled late does not move
/// them. The clock time given with each chunk is only a check on the count: it
/// disagrees by about a chunk or more when the hardware overwrote samples
/// before they were read.
#[derive(Debug, Default)]
pub struct Sampler {
    level: Option<bool>,
    end_ns: Option<u64>, // the time after the last sample so far
    lost: bool,          // samples are missing since the last edge
    gaps: u64,
}

impl Sampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next chunk, first sample in the lowest bit of the first byte.
    /// `end_us` is the clock when the chunk was complete. The first level seen
    /// is passed on as an edge.
    pub fn feed(&mut self, chunk: &[u8], end_us: u64, out: &mut impl FnMut(PinEvent)) {
        let samples = u64::try_from(chunk.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(8);
        let length_ns = samples.saturating_mul(SAMPLE_NS);
        let by_clock = end_us.saturating_mul(1000).saturating_sub(length_ns);
        let start_ns = match self.end_ns {
            Some(end) if end.abs_diff(by_clock) <= length_ns / 2 => end,
            Some(end) => {
                self.gaps = self.gaps.saturating_add(1);
                self.lost = true;
                // Never before a time already given out.
                by_clock.max(end)
            }
            None => by_clock,
        };
        let mut at_ns = start_ns;
        for bytes in chunk.chunks(4) {
            let mut word = [0; 4];
            for (to, from) in word.iter_mut().zip(bytes) {
                *to = *from;
            }
            let count = u32::try_from(bytes.len()).unwrap_or(4).saturating_mul(8);
            self.word(u32::from_le_bytes(word), count, at_ns, out);
            at_ns = at_ns.saturating_add(u64::from(count).saturating_mul(SAMPLE_NS));
        }
        self.end_ns = Some(at_ns);
    }

    /// The time after the last sample: no later edge can be earlier than this.
    pub fn now_ns(&self) -> u64 {
        self.end_ns.unwrap_or(0)
    }

    /// How often samples went missing.
    pub fn gaps(&self) -> u64 {
        self.gaps
    }

    pub fn level(&self) -> Option<bool> {
        self.level
    }

    fn word(&mut self, word: u32, count: u32, at_ns: u64, out: &mut impl FnMut(PinEvent)) {
        let mut done = 0;
        while done < count {
            let rest = word.checked_shr(done).unwrap_or(0);
            // Skip samples at the level the bus is already at.
            let same = match self.level {
                Some(true) => rest.trailing_ones(),
                Some(false) => rest.trailing_zeros(),
                None => 0,
            };
            done = done.saturating_add(same);
            if done >= count {
                return;
            }
            let high = word.checked_shr(done).unwrap_or(0) & 1 == 1;
            self.level = Some(high);
            let offset = u64::from(done).saturating_mul(SAMPLE_NS);
            let edge = Edge {
                at_ns: at_ns.saturating_add(offset),
                high,
            };
            out(if std::mem::take(&mut self.lost) {
                PinEvent::Lost(edge)
            } else {
                PinEvent::Edge(edge)
            });
        }
    }
}
