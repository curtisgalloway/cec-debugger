// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! The newest raw edges, four bytes each.

use cec_decode::{Edge, PinEvent, PinWriter};

use crate::SAMPLE_NS;

const LOST: u32 = 1 << 31;
const HIGH: u32 = 1 << 30;
/// The rest of an entry is the time since the one before it, in samples.
const TICKS: u32 = HIGH - 1;

/// A ring of the newest edges. When it is full, a new edge replaces the oldest.
#[derive(Debug)]
pub struct History {
    entries: Vec<u32>,
    capacity: usize,
    oldest: usize,
    before_ns: u64, // the time the oldest entry counts from
    last_ns: u64,   // the time of the newest entry
}

impl History {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            entries: Vec::with_capacity(capacity),
            capacity,
            oldest: 0,
            before_ns: 0,
            last_ns: 0,
        }
    }

    /// A copy, or None when there is no memory for one.
    pub fn try_clone(&self) -> Option<Self> {
        let mut entries = Vec::new();
        entries.try_reserve_exact(self.entries.len()).ok()?;
        entries.extend_from_slice(&self.entries);
        Some(Self { entries, ..*self })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, event: PinEvent) {
        let (edge, lost) = match event {
            PinEvent::Edge(edge) => (edge, 0),
            PinEvent::Lost(edge) => (edge, LOST),
        };
        if self.is_empty() {
            self.before_ns = edge.at_ns;
            self.last_ns = edge.at_ns;
        }
        // A silence too long for one entry (nine minutes) takes several, which
        // repeat the level before it.
        while self.ticks_to(edge.at_ns) > u64::from(TICKS) {
            self.append(TICKS | if edge.high { 0 } else { HIGH });
        }
        let ticks = u32::try_from(self.ticks_to(edge.at_ns)).unwrap_or(TICKS);
        self.append(ticks | lost | if edge.high { HIGH } else { 0 });
    }

    /// The edges, oldest first.
    pub fn events(&self) -> impl Iterator<Item = PinEvent> {
        let (newer, older) = self
            .entries
            .split_at_checked(self.oldest)
            .unwrap_or_default();
        let mut at_ns = self.before_ns;
        let mut level = None;
        older.iter().chain(newer).filter_map(move |&entry| {
            at_ns = at_ns.saturating_add(length_ns(entry));
            let high = entry & HIGH != 0;
            if level.replace(high) == Some(high) && entry & LOST == 0 {
                return None;
            }
            let edge = Edge { at_ns, high };
            Some(if entry & LOST == 0 {
                PinEvent::Edge(edge)
            } else {
                PinEvent::Lost(edge)
            })
        })
    }

    /// Writes the edges as a `.pin` trace, a piece at a time, until `write`
    /// fails. `boot_unix_us` is the time of day when the edges' clock was zero.
    pub fn write_pin<E>(
        &self,
        now_ns: u64,
        boot_unix_us: u64,
        mut write: impl FnMut(&str) -> Result<(), E>,
    ) -> Result<(), E> {
        const PIECE: usize = 1024;
        let mut events = self.events();
        let Some(PinEvent::Edge(first) | PinEvent::Lost(first)) = events.next() else {
            return Ok(());
        };
        let start_unix_us = match boot_unix_us {
            0 => 0,
            boot => boot.saturating_add(first.at_ns / 1000),
        };
        let (mut writer, mut text) = PinWriter::new(first.at_ns, start_unix_us, first.high);
        for event in events {
            let (edge, lost) = match event {
                PinEvent::Edge(edge) => (edge, false),
                PinEvent::Lost(edge) => (edge, true),
            };
            text.push_str(&writer.poll(edge.at_ns));
            text.push_str(&writer.feed(edge, lost));
            if text.len() >= PIECE {
                write(&text)?;
                text.clear();
            }
        }
        text.push_str(&writer.poll(now_ns));
        write(&text)
    }

    fn ticks_to(&self, at_ns: u64) -> u64 {
        at_ns.saturating_sub(self.last_ns) / SAMPLE_NS
    }

    fn append(&mut self, entry: u32) {
        self.last_ns = self.last_ns.saturating_add(length_ns(entry));
        if self.entries.len() < self.capacity {
            self.entries.push(entry);
            return;
        }
        if let Some(slot) = self.entries.get_mut(self.oldest) {
            self.before_ns = self.before_ns.saturating_add(length_ns(*slot));
            *slot = entry;
        }
        self.oldest = self.oldest.saturating_add(1);
        if self.oldest >= self.capacity {
            self.oldest = 0;
        }
    }
}

fn length_ns(entry: u32) -> u64 {
    u64::from(entry & TICKS).saturating_mul(SAMPLE_NS)
}
