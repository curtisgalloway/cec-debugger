// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Edges to frames, as they happen.

use cec_decode::{Deglitcher, Frame, FrameDecoder, PinEvent};

/// The ringing filter and the frame decoder, joined.
#[derive(Debug, Default)]
pub struct Tap {
    filter: Deglitcher,
    decoder: FrameDecoder,
}

impl Tap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, event: PinEvent, out: &mut impl FnMut(Frame)) {
        let edge = match event {
            PinEvent::Edge(edge) => edge,
            PinEvent::Lost(edge) => {
                // The held edge came before the gap.
                let held = self.filter.flush().and_then(|e| self.decoder.feed(e));
                held.into_iter()
                    .chain(self.decoder.lost())
                    .for_each(&mut *out);
                edge
            }
        };
        if let Some(edge) = self.filter.feed(edge)
            && let Some(frame) = self.decoder.feed(edge)
        {
            out(frame);
        }
    }

    /// Finishes what a quiet bus has decided. Every edge before `now_ns` must
    /// have been fed.
    pub fn poll(&mut self, now_ns: u64, out: &mut impl FnMut(Frame)) {
        let held = self.filter.poll(now_ns).and_then(|e| self.decoder.feed(e));
        held.into_iter()
            .chain(self.decoder.poll(now_ns))
            .for_each(out);
    }

    /// The number of glitches removed.
    pub fn removed(&self) -> u64 {
        self.filter.removed()
    }
}
