// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! A known signal, and the judge of how well it was captured.
//!
//! The self-check firmware plays [`patterns`] in a loop on an unused pin that
//! it also listens to. [`Judge`] compares what was heard with what was played.

use cec_decode::{Edge, Frame, PinEvent};

use crate::SAMPLE_NS;

/// Every pattern ends high for this long, which nothing inside one does.
const REST: u16 = 24_000;
const REST_AT_LEAST: u64 = 20_000;
/// A sample can fall on either side of an edge.
const TOLERANCE: u64 = 1;
/// The transmitter's memory, less one for its end mark. A pattern that fits is
/// played by hardware alone, so a busy processor cannot distort it.
pub const MAX_PULSES: usize = 95;

/// A low time and the high time after it, in samples.
pub type Pulse = (u16, u16);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub pulses: Vec<Pulse>,
    /// The bytes and acknowledgment, when the pattern is a CEC frame.
    pub frame: Option<(Vec<u8>, bool)>,
}

/// CEC frames, clean and ringing worse than a real bus, and a burst faster than
/// any real one.
pub fn patterns() -> Vec<Pattern> {
    // Glitches after each rising edge: high time, then low time. 1.5, 3 and
    // 55 us; the shortest seen on a real bus was 1.4 us.
    const HEAVY: &[Pulse] = &[(4, 3), (10, 6), (20, 110)];
    const LIGHT: &[Pulse] = &[(3, 3)];
    vec![
        frame(&[0x40], false, &[]),
        frame(&[0x04, 0x8f], true, HEAVY),
        frame(&[0x40, 0x90, 0x00], true, LIGHT),
        Pattern {
            pulses: rest(vec![(3, 5); 90]),
            frame: None,
        },
        frame(&[0x4f, 0x36], true, HEAVY),
        Pattern {
            pulses: rest(vec![(80, 120); 90]),
            frame: None,
        },
    ]
}

fn frame(bytes: &[u8], ack: bool, glitches: &[Pulse]) -> Pattern {
    let mut pulses = Vec::new();
    // The numbers are samples: half microseconds.
    let mut pulse = |low: u16, total: u16| {
        let mut low = low;
        let mut left = total.saturating_sub(low);
        for &(high, glitch) in glitches {
            pulses.push((low, high));
            left = left.saturating_sub(high).saturating_sub(glitch);
            low = glitch;
        }
        pulses.push((low, left));
    };
    pulse(7400, 9000);
    let broadcast = bytes.first().is_some_and(|b| b & 0xf == 0xf);
    for (i, byte) in bytes.iter().enumerate() {
        let last = i.saturating_add(1) == bytes.len();
        let bits = (0..8_u32)
            .rev()
            .map(|n| byte.checked_shr(n).unwrap_or(0) & 1 == 1);
        for one in bits.chain([last, ack == broadcast]) {
            pulse(if one { 1200 } else { 3000 }, 4800);
        }
    }
    Pattern {
        pulses: rest(pulses),
        frame: Some((bytes.to_vec(), ack)),
    }
}

fn rest(mut pulses: Vec<Pulse>) -> Vec<Pulse> {
    if let Some(last) = pulses.last_mut() {
        last.1 = REST;
    }
    pulses
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Score {
    pub edges: u64,
    /// Patterns heard exactly as played.
    pub good: u64,
    /// Heard with an edge missing, added or out of place.
    pub bad: u64,
    /// Played but not heard.
    pub missed: u64,
    pub frames_good: u64,
    pub frames_bad: u64,
}

impl Score {
    /// Whether everything heard was right, and there was enough of it.
    pub fn passed(&self) -> bool {
        self.good >= 100
            && self.frames_good >= 50
            && self.bad == 0
            && self.missed == 0
            && self.frames_bad == 0
    }
}

#[derive(Debug)]
pub struct Judge {
    patterns: Vec<Pattern>,
    frames: Vec<(Vec<u8>, bool)>,
    next: Option<usize>, // the pattern due; None until one was recognized
    next_frame: Option<usize>,
    heard: Vec<u64>, // the times between the edges of the pattern being heard
    last_ns: Option<u64>,
    whole: bool, // the pattern being heard was heard from its start
    score: Score,
}

impl Judge {
    pub fn new(patterns: Vec<Pattern>) -> Self {
        Self {
            frames: patterns.iter().filter_map(|p| p.frame.clone()).collect(),
            patterns,
            next: None,
            next_frame: None,
            heard: Vec::new(),
            last_ns: None,
            whole: false,
            score: Score::default(),
        }
    }

    pub fn score(&self) -> Score {
        self.score
    }

    pub fn event(&mut self, event: PinEvent) {
        let (PinEvent::Edge(edge) | PinEvent::Lost(edge)) = event;
        self.score.edges = self.score.edges.saturating_add(1);
        let Edge { at_ns, high } = edge;
        let Some(last) = self.last_ns.replace(at_ns) else {
            return;
        };
        let samples = at_ns.saturating_sub(last) / SAMPLE_NS;
        if !high && samples >= REST_AT_LEAST {
            if self.whole {
                self.finish();
            }
            self.heard.clear();
            self.whole = true;
        } else if self.heard.len() <= MAX_PULSES.saturating_mul(2) {
            self.heard.push(samples);
        }
    }

    pub fn frame(&mut self, frame: &Frame) {
        let is = |(bytes, ack): &(Vec<u8>, bool)| {
            frame.complete && frame.ack == *ack && frame.bytes == *bytes
        };
        let found = self.frames.iter().position(is);
        let score = &mut self.score;
        match (found, self.next_frame) {
            (Some(i), None) => self.next_frame = Some(after(i, self.frames.len())),
            // The first frames may have been cut off by the start.
            (None, None) => {}
            (Some(i), Some(due)) if i == due => {
                score.frames_good = score.frames_good.saturating_add(1);
                self.next_frame = Some(after(i, self.frames.len()));
            }
            (found, Some(due)) => {
                score.frames_bad = score.frames_bad.saturating_add(1);
                self.next_frame = Some(after(found.unwrap_or(due), self.frames.len()));
            }
        }
    }

    fn finish(&mut self) {
        let found = self.patterns.iter().position(|p| matches(p, &self.heard));
        let count = self.patterns.len();
        let due = self.next;
        self.next = found.or(due).map(|i| after(i, count));
        let Some(mut due) = due else {
            return;
        };
        let Some(found) = found else {
            self.score.bad = self.score.bad.saturating_add(1);
            return;
        };
        self.score.good = self.score.good.saturating_add(1);
        while due != found {
            self.score.missed = self.score.missed.saturating_add(1);
            due = after(due, count);
        }
    }
}

fn after(i: usize, count: usize) -> usize {
    let next = i.saturating_add(1);
    if next < count { next } else { 0 }
}

/// Whether the times between edges are the pattern's, up to its final rest.
fn matches(pattern: &Pattern, heard: &[u64]) -> bool {
    let mut played: Vec<u64> = pattern
        .pulses
        .iter()
        .flat_map(|&(low, high)| [u64::from(low), u64::from(high)])
        .collect();
    played.pop();
    played.len() == heard.len()
        && played
            .iter()
            .zip(heard)
            .all(|(a, b)| a.abs_diff(*b) <= TOLERANCE)
}
