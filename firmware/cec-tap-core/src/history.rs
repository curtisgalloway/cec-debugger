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
    replaced: u64,  // how many entries there were before the oldest
    before_ns: u64, // the time the oldest entry counts from
    last_ns: u64,   // the time of the newest entry
}

/// How far a reader of a [`History`] has come.
#[derive(Debug)]
pub struct Reader {
    next: u64,
    end: u64,
    at_ns: u64,
    level: Option<bool>,
    lost: bool,
}

impl History {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            entries: Vec::with_capacity(capacity),
            capacity,
            oldest: 0,
            replaced: 0,
            before_ns: 0,
            last_ns: 0,
        }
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

    /// Reads from the oldest edge to the one that is newest now.
    pub fn reader(&self) -> Reader {
        Reader {
            next: self.replaced,
            end: self.replaced.saturating_add(self.entries.len() as u64),
            at_ns: self.before_ns,
            level: None,
            lost: false,
        }
    }

    /// The next edges, `most` of them or fewer, or none at the end. New edges
    /// may be added between two reads. When they have replaced some that were
    /// still to be read, the next one is marked as following a loss.
    pub fn read(&self, reader: &mut Reader, most: usize) -> Vec<PinEvent> {
        let mut events = Vec::with_capacity(most);
        if reader.next < self.replaced {
            reader.next = self.replaced;
            reader.end = reader.end.max(self.replaced.saturating_add(1));
            reader.at_ns = self.before_ns;
            reader.lost = true;
        }
        while events.len() < most && reader.next < reader.end {
            let Some(entry) = self.entry(reader.next) else {
                break;
            };
            reader.next = reader.next.saturating_add(1);
            reader.at_ns = reader.at_ns.saturating_add(length_ns(entry));
            let high = entry & HIGH != 0;
            let lost = std::mem::take(&mut reader.lost) || entry & LOST != 0;
            if reader.level.replace(high) == Some(high) && !lost {
                continue;
            }
            let edge = Edge {
                at_ns: reader.at_ns,
                high,
            };
            events.push(if lost {
                PinEvent::Lost(edge)
            } else {
                PinEvent::Edge(edge)
            });
        }
        events
    }

    /// The entry with this number, counting every one there has ever been.
    fn entry(&self, number: u64) -> Option<u32> {
        let after_oldest = usize::try_from(number.checked_sub(self.replaced)?).ok()?;
        let index = self.oldest.checked_add(after_oldest)?;
        let index = index.checked_sub(self.capacity).unwrap_or(index);
        self.entries.get(index).copied()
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
            self.replaced = self.replaced.saturating_add(1);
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

/// Writes edges as a `.pin` trace, a piece at a time, until `write` fails.
/// `read` gives the next few edges, and none at the end. `boot_unix_us` is the
/// time of day when the edges' clock was zero.
pub fn write_pin<E>(
    mut read: impl FnMut() -> Vec<PinEvent>,
    now_ns: u64,
    boot_unix_us: u64,
    mut write: impl FnMut(&str) -> Result<(), E>,
) -> Result<(), E> {
    const PIECE: usize = 1024;
    let mut events = read().into_iter();
    let Some(PinEvent::Edge(first) | PinEvent::Lost(first)) = events.next() else {
        return Ok(());
    };
    let start_unix_us = match boot_unix_us {
        0 => 0,
        boot => boot.saturating_add(first.at_ns / 1000),
    };
    let (mut writer, mut text) = PinWriter::new(first.at_ns, start_unix_us, first.high);
    let mut end_ns = now_ns;
    loop {
        for event in events {
            let (edge, lost) = match event {
                PinEvent::Edge(edge) => (edge, false),
                PinEvent::Lost(edge) => (edge, true),
            };
            end_ns = end_ns.max(edge.at_ns);
            text.push_str(&writer.poll(edge.at_ns));
            text.push_str(&writer.feed(edge, lost));
            if text.len() >= PIECE {
                write(&text)?;
                text.clear();
            }
        }
        let more = read();
        if more.is_empty() {
            break;
        }
        events = more.into_iter();
    }
    text.push_str(&writer.poll(end_ns));
    write(&text)
}
