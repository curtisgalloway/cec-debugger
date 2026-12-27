// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! The trace format of `cec-ctl --store-pin`, read and written.
//!
//! After a `#` header, each line is `seconds 0xEVENT`: event 0 is the bus low
//! and 1 high, and 0x10 a state line with more columns. 0x10000 is added when
//! events were lost before the line.

use std::fmt;

use crate::deglitch::GLITCH_NS;
use crate::frame::{DATA_PERIOD_MAX_NS, START_PERIOD_MAX_NS};
use crate::{Deglitcher, Edge};

const LOST: u32 = 0x10000;
const EVENT: u32 = 0xffff;
const NS_PER_S: u64 = 1_000_000_000;
const US_PER_S: u64 = 1_000_000;
// cec-tap's end-of-bit marker, from its Deglitcher.end_of_bit.
const START_PERIOD_NS: u64 = 4_500_000;
const DATA_PERIOD_NS: u64 = 2_400_000;
/// A longer low time than this is a start bit.
const START_LOW_ABOVE_NS: u64 = 2_500_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinEvent {
    Edge(Edge),
    /// Edges are missing before this one.
    Lost(Edge),
}

/// What a trace's header says its times mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinClock {
    start_ns: u64,      // start_monotonic
    start_unix_us: u64, // start_timeofday
}

impl PinClock {
    /// Milliseconds since 1970 at a time in the trace.
    pub fn unix_ms(&self, at_ns: u64) -> u64 {
        let delta_us = at_ns.abs_diff(self.start_ns) / 1000;
        let unix_us = if at_ns >= self.start_ns {
            self.start_unix_us.saturating_add(delta_us)
        } else {
            self.start_unix_us.saturating_sub(delta_us)
        };
        unix_us / 1000
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PinTrace {
    pub events: Vec<PinEvent>,
    /// None when the header lacks either start time.
    pub clock: Option<PinClock>,
}

/// Why a trace could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinError {
    pub line: usize,
    pub reason: &'static str,
}

impl fmt::Display for PinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.reason)
    }
}

impl std::error::Error for PinError {}

impl PinTrace {
    pub fn parse(text: &str) -> Result<PinTrace, PinError> {
        let mut events = Vec::new();
        let (mut start_ns, mut start_unix_us) = (None, None);
        let mut lost = false;
        let mut empty = true;
        for (number, line) in (1..).zip(text.lines()) {
            let error = |reason| PinError {
                line: number,
                reason,
            };
            let mut columns = line.split_whitespace();
            let Some(first) = columns.next() else {
                continue;
            };
            empty = false;
            if let Some(comment) = line.trim_start().strip_prefix('#') {
                let mut words = comment.split_whitespace();
                let slot = match words.next() {
                    Some("start_monotonic") => &mut start_ns,
                    Some("start_timeofday") => &mut start_unix_us,
                    _ => continue,
                };
                let time = words.next().and_then(nanoseconds);
                *slot = Some(time.ok_or_else(|| error("bad start time"))?);
                continue;
            }
            let at_ns = nanoseconds(first).ok_or_else(|| error("bad time"))?;
            let event = columns.next().ok_or_else(|| error("missing event"))?;
            let event = hex(event).ok_or_else(|| error("bad event"))?;
            lost |= event & LOST != 0;
            let high = match event & EVENT {
                0 => false,
                1 => true,
                _ => continue,
            };
            if columns.next().is_some() {
                return Err(error("extra column"));
            }
            let edge = Edge { at_ns, high };
            events.push(if std::mem::take(&mut lost) {
                PinEvent::Lost(edge)
            } else {
                PinEvent::Edge(edge)
            });
        }
        if empty {
            return Err(PinError {
                line: 1,
                reason: "the file is empty",
            });
        }
        let clock = start_ns
            .zip(start_unix_us)
            .map(|(start_ns, time)| PinClock {
                start_ns,
                start_unix_us: time / 1000,
            });
        Ok(PinTrace { events, clock })
    }
}

/// Reads `seconds.fraction`, with up to nine digits of fraction.
fn nanoseconds(text: &str) -> Option<u64> {
    let (seconds, fraction) = text.split_once('.')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(seconds) || !digits(fraction) {
        return None;
    }
    let scale = 10_u64.checked_pow(9_u32.checked_sub(u32::try_from(fraction.len()).ok()?)?)?;
    seconds
        .parse::<u64>()
        .ok()?
        .checked_mul(NS_PER_S)?
        .checked_add(fraction.parse::<u64>().ok()?.checked_mul(scale)?)
}

fn hex(text: &str) -> Option<u32> {
    let digits = text.strip_prefix("0x")?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

fn line(at_ns: u64, event: u32) -> String {
    format!("{}.{:09} 0x{event:x}\n", at_ns / NS_PER_S, at_ns % NS_PER_S)
}

/// Writes a trace that `cec-ctl --analyze-pin` can read, as the edges happen.
///
/// Edges are written as they come, ringing and all. `cec-ctl` also needs a
/// line to end a frame's last bit: [`poll`](Self::poll) writes it once the bus
/// has gone quiet.
#[derive(Debug)]
pub struct PinWriter {
    filter: Deglitcher,  // tells real pulses from glitches
    fell: Option<u64>,   // the newest real falling edge
    rose: Option<u64>,   // the newest real rising edge
    marked: Option<u64>, // the rising edge of the last pulse marked
}

impl PinWriter {
    /// Returns the writer, and the header with the bus level at `start_ns`.
    pub fn new(start_ns: u64, start_unix_us: u64, high: bool) -> (Self, String) {
        let mut writer = PinWriter {
            filter: Deglitcher::new(),
            fell: None,
            rose: None,
            marked: None,
        };
        let header = format!(
            "# cec-ctl --store-pin\n\
             # version 2\n\
             # start_monotonic {}.{:09}\n\
             # start_timeofday {}.{:06}\n\
             # log_addr_mask 0x0000\n\
             # phys_addr f.f.f.f\n",
            start_ns / NS_PER_S,
            start_ns % NS_PER_S,
            start_unix_us / US_PER_S,
            start_unix_us % US_PER_S,
        );
        let first = writer.feed(
            Edge {
                at_ns: start_ns,
                high,
            },
            false,
        );
        (writer, header + &first)
    }

    /// The line for one edge. `lost` says edges are missing before it.
    pub fn feed(&mut self, edge: Edge, lost: bool) -> String {
        if lost {
            // A marker must not be worked out from times across the gap.
            self.filter.flush();
            self.fell = None;
            self.rose = None;
        }
        if let Some(passed) = self.filter.feed(edge) {
            self.observe(passed);
        }
        let event = u32::from(edge.high) | if lost { LOST } else { 0 };
        line(edge.at_ns, event)
    }

    /// The end-of-bit marker, once, when the bus has been quiet for longer
    /// than a bit can last. Its time is the last bit's nominal end. Empty
    /// otherwise.
    pub fn poll(&mut self, now_ns: u64) -> String {
        if let Some(passed) = self.filter.poll(now_ns) {
            self.observe(passed);
        }
        self.marker(now_ns)
            .map(|at_ns| line(at_ns, 1))
            .unwrap_or_default()
    }

    fn observe(&mut self, edge: Edge) {
        if edge.high {
            self.rose = Some(edge.at_ns);
        } else {
            self.fell = Some(edge.at_ns);
        }
    }

    fn marker(&mut self, now_ns: u64) -> Option<u64> {
        let (fell, rose) = (self.fell?, self.rose?);
        if self.filter.holding() || self.marked == Some(rose) {
            return None;
        }
        // None while the bus is low: it fell after it last rose.
        let low = rose.checked_sub(fell)?;
        if low == 0 || low >= START_PERIOD_NS {
            return None;
        }
        let (period, longest) = if low > START_LOW_ABOVE_NS {
            (START_PERIOD_NS, START_PERIOD_MAX_NS)
        } else {
            (DATA_PERIOD_NS, DATA_PERIOD_MAX_NS)
        };
        let at_ns = fell.checked_add(period)?;
        // Until then the next bit may still come, and a line must not be
        // written ahead of an earlier one.
        if at_ns <= rose || now_ns.checked_sub(fell)? <= longest.saturating_add(GLITCH_NS) {
            return None;
        }
        self.marked = Some(rose);
        Some(at_ns)
    }
}
