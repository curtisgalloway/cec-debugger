// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Removes ringing: the shortest real CEC pulse is about 400 us.

use crate::Edge;

/// A pulse shorter than this is a glitch.
pub(crate) const GLITCH_NS: u64 = 100_000;

/// Removes pulses shorter than 100 us from a stream of edges.
///
/// The newest edge is held until the next one, or the time given to
/// [`poll`](Self::poll), shows it was not the start of a glitch. A glitch loses
/// both edges, so the level carries on as before it.
#[derive(Debug, Default)]
pub struct Deglitcher {
    level: Option<bool>, // level after the last edge passed on
    held: Option<Edge>,
    removed: u64,
}

impl Deglitcher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes one edge; returns the edge that is now safe to pass on. Repeated
    /// levels are ignored.
    pub fn feed(&mut self, edge: Edge) -> Option<Edge> {
        let current = self.held.map(|held| held.high).or(self.level);
        if current == Some(edge.high) {
            return None;
        }
        if let Some(held) = self.held
            && edge
                .at_ns
                .checked_sub(held.at_ns)
                .is_some_and(|width| width < GLITCH_NS)
        {
            self.held = None;
            self.removed = self.removed.saturating_add(1);
            return None;
        }
        let out = self.flush();
        self.held = Some(edge);
        out
    }

    /// Releases an edge that has been held for 100 us.
    pub fn poll(&mut self, now_ns: u64) -> Option<Edge> {
        let held = self.held?;
        if now_ns.checked_sub(held.at_ns)? < GLITCH_NS {
            return None;
        }
        self.flush()
    }

    /// Releases the held edge, as at the end of the stream.
    pub fn flush(&mut self) -> Option<Edge> {
        let edge = self.held.take()?;
        self.level = Some(edge.high);
        Some(edge)
    }

    /// The number of glitches removed.
    pub fn removed(&self) -> u64 {
        self.removed
    }

    pub(crate) fn holding(&self) -> bool {
        self.held.is_some()
    }
}
