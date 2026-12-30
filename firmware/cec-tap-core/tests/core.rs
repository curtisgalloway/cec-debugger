// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

use std::convert::Infallible;

use cec_decode::{Edge, Frame, PinEvent, PinTrace};
use cec_tap_core::command::{Command, parse};
use cec_tap_core::selfcheck::{Judge, MAX_PULSES, Pattern, Score, patterns};
use cec_tap_core::{History, SAMPLE_NS, Sampler, Tap, write_pin};

const CHUNK: usize = 2048;
const CHUNK_US: u64 = CHUNK as u64 * 8 * SAMPLE_NS / 1000;
const START_US: u64 = 5_000_000;

/// The bus as the board samples it, `times` rounds of the patterns.
fn samples(patterns: &[Pattern], times: usize) -> Vec<u8> {
    let mut bits = vec![true; 30_000];
    for pattern in std::iter::repeat_n(patterns, times).flatten() {
        for &(low, high) in &pattern.pulses {
            bits.extend(std::iter::repeat_n(false, low.into()));
            bits.extend(std::iter::repeat_n(true, high.into()));
        }
    }
    bits.resize(bits.len().next_multiple_of(CHUNK * 8), true);
    bits.chunks(8)
        .map(|b| (0..8).fold(0, |byte, i| byte | u8::from(b[i]) << i))
        .collect()
}

/// Runs samples through everything, skipping the chunks `skip` picks.
fn run(samples: &[u8], skip: impl Fn(usize) -> bool) -> (Score, u64, Vec<PinEvent>, Vec<Frame>) {
    let (mut sampler, mut tap) = (Sampler::new(), Tap::new());
    let mut judge = Judge::new(patterns());
    let (mut all, mut frames) = (Vec::new(), Vec::new());
    for (i, chunk) in samples.chunks(CHUNK).enumerate() {
        if skip(i) {
            continue;
        }
        // Handled up to 1 ms late, as under load.
        let late = (i as u64 * 377) % 1000;
        let end_us = START_US + (i as u64 + 1) * CHUNK_US + late;
        let mut events = Vec::new();
        sampler.feed(chunk, end_us, &mut |e| events.push(e));
        let mut new = Vec::new();
        for event in &events {
            judge.event(*event);
            tap.feed(*event, &mut |f| new.push(f));
        }
        tap.poll(sampler.now_ns(), &mut |f| new.push(f));
        new.iter().for_each(|f| judge.frame(f));
        all.extend(events);
        frames.extend(new);
    }
    (judge.score(), sampler.gaps(), all, frames)
}

#[test]
fn patterns_fit_the_transmitter() {
    for pattern in patterns() {
        assert!(pattern.pulses.len() <= MAX_PULSES);
        assert!(pattern.pulses.iter().all(|p| p.0 > 0 && p.1 > 0));
        assert!(
            pattern
                .pulses
                .iter()
                .all(|p| p.0 < 1 << 15 && p.1 < 1 << 15)
        );
    }
}

#[test]
fn a_clean_capture_passes() {
    let (score, gaps, _, frames) = run(&samples(&patterns(), 30), |_| false);
    assert_eq!(gaps, 0);
    assert!(score.passed(), "{score:?}");
    // All but the first pattern and frame, which only find the place, and the
    // last pattern, whose rest has no end.
    assert_eq!(score.good, 30 * 6 - 2);
    assert_eq!(score.frames_good, 30 * 4 - 1);
    assert_eq!(frames.len(), 30 * 4);
}

#[test]
fn lost_samples_are_noticed_and_failed() {
    let (score, gaps, events, _) = run(&samples(&patterns(), 30), |i| i == 100);
    assert_eq!(gaps, 1);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, PinEvent::Lost(_)))
            .count(),
        1
    );
    assert!(!score.passed(), "{score:?}");
    assert!(score.good > 150, "it finds its place again: {score:?}");
}

#[test]
fn one_lost_glitch_fails() {
    let data = samples(&patterns(), 30);
    let mut bits = 0;
    let mut damaged = data.clone();
    for i in 60_000..data.len() {
        // A lone low run inside one byte: fill it in.
        if data[i] == 0b1100_0111 || data[i] == 0b1110_0011 || data[i] == 0b1000_1111 {
            damaged[i] = 0xff;
            bits += 1;
            break;
        }
    }
    assert_eq!(bits, 1, "the signal holds a glitch to remove");
    let (score, gaps, _, _) = run(&damaged, |_| false);
    assert_eq!((gaps, score.bad), (0, 1));
    assert!(!score.passed());
}

#[test]
fn silence_does_not_pass() {
    let (score, ..) = run(&vec![0xff; CHUNK * 50], |_| false);
    assert!(!score.passed());
}

#[test]
fn sampler_times_and_order() {
    let mut sampler = Sampler::new();
    let mut events = Vec::new();
    // Low for 3 samples, high for 2, then low; five bytes, so an odd tail.
    sampler.feed(&[0b0001_1000, 0, 0, 0, 0x80], 1020, &mut |e| events.push(e));
    let edge = |at_ns, high| PinEvent::Edge(Edge { at_ns, high });
    assert_eq!(
        events,
        [
            edge(1_000_000, false),
            edge(1_001_500, true),
            edge(1_002_500, false),
            edge(1_019_500, true),
        ]
    );
    assert_eq!(sampler.now_ns(), 1_020_000);
}

#[test]
fn sampler_reports_loss_even_without_a_level_change() {
    let mut sampler = Sampler::new();
    let mut events = Vec::new();
    let high = [0xff; CHUNK];
    sampler.feed(&high, 10_000, &mut |_| {});
    sampler.feed(&high, 10_000 + 3 * CHUNK_US, &mut |e| events.push(e));
    assert_eq!((sampler.gaps(), events.len()), (1, 0));
    sampler.feed(&[0; CHUNK], 10_000 + 4 * CHUNK_US, &mut |e| events.push(e));
    let at_ns = (10_000 + 3 * CHUNK_US) * 1000;
    assert_eq!(events, [PinEvent::Lost(Edge { at_ns, high: false })]);
}

#[test]
fn sampler_never_goes_back() {
    let mut sampler = Sampler::new();
    sampler.feed(&[0xff; CHUNK], 1_000_000, &mut |_| {});
    let before = sampler.now_ns();
    sampler.feed(&[0; CHUNK], 5, &mut |e| {
        assert!(matches!(e, PinEvent::Lost(edge) if edge.at_ns >= before));
    });
    sampler.feed(&[], u64::MAX, &mut |_| {});
    assert!(sampler.now_ns() >= before);
}

#[test]
fn history_keeps_the_newest_edges() {
    let (.., events, _) = run(&samples(&patterns(), 5), |i| i == 20);
    let mut history = History::new(100_000);
    let mut small = History::new(500);
    assert!(history.is_empty());
    for event in &events {
        history.push(*event);
        small.push(*event);
    }
    assert_eq!(contents(&history), events);
    assert_eq!(small.len(), 500);
    assert_eq!(contents(&small), events[events.len() - 500..]);
}

#[test]
fn history_survives_a_long_silence() {
    let hour = 3_600_000_000_000;
    let events = [
        PinEvent::Edge(Edge {
            at_ns: 1000,
            high: true,
        }),
        PinEvent::Edge(Edge {
            at_ns: hour,
            high: false,
        }),
        PinEvent::Edge(Edge {
            at_ns: hour + 500,
            high: true,
        }),
    ];
    let mut history = History::new(50);
    events.iter().for_each(|e| history.push(*e));
    assert_eq!(contents(&history), events);
}

fn edge(at_us: u64, high: bool) -> Edge {
    let at_ns = at_us * 1000;
    Edge { at_ns, high }
}

/// Everything in the history, read a few edges at a time.
fn contents(history: &History) -> Vec<PinEvent> {
    let mut reader = history.reader();
    let mut events = Vec::new();
    loop {
        let piece = history.read(&mut reader, 7);
        assert!(piece.len() <= 7);
        if piece.is_empty() {
            return events;
        }
        events.extend(piece);
    }
}

#[test]
fn reading_the_history_stops_where_it_ended_at_the_start() {
    let mut history = History::new(100);
    (0..10).for_each(|n| history.push(PinEvent::Edge(edge(n, n % 2 == 0))));
    let mut reader = history.reader();
    assert_eq!(history.read(&mut reader, 6).len(), 6);
    (10..20).for_each(|n| history.push(PinEvent::Edge(edge(n, n % 2 == 0))));
    let rest = history.read(&mut reader, 100);
    let expected: Vec<_> = (6..10)
        .map(|n| PinEvent::Edge(edge(n, n % 2 == 0)))
        .collect();
    assert_eq!(rest, expected);
    assert!(history.read(&mut reader, 100).is_empty());
}

#[test]
fn a_reader_too_slow_for_the_bus_reports_the_loss() {
    let mut history = History::new(10);
    let push = |history: &mut History, from, to| {
        (from..to).for_each(|n| history.push(PinEvent::Edge(edge(n, n % 2 == 0))));
    };
    push(&mut history, 0, 10);
    let (mut slow, mut stuck) = (history.reader(), history.reader());
    assert_eq!(history.read(&mut slow, 2).len(), 2);
    push(&mut history, 10, 15);
    let rest = history.read(&mut slow, 100);
    assert_eq!(rest.len(), 5);
    assert_eq!(rest[0], PinEvent::Lost(edge(5, false)));
    assert_eq!(rest[1], PinEvent::Edge(edge(6, true)));
    // Everything it had still to read is gone, which must show too.
    push(&mut history, 15, 40);
    let rest = history.read(&mut stuck, 100);
    assert_eq!(rest, [PinEvent::Lost(edge(30, true))]);
    assert!(history.read(&mut stuck, 100).is_empty());
}

fn pin_text(history: &History, now_ns: u64, boot: u64) -> String {
    let mut text = String::new();
    let mut reader = history.reader();
    write_pin(
        || history.read(&mut reader, 100),
        now_ns,
        boot,
        |piece| {
            text.push_str(piece);
            Ok::<_, Infallible>(())
        },
    )
    .unwrap();
    text
}

#[test]
fn a_trace_of_the_history_decodes_to_the_same_frames() {
    let (.., events, frames) = run(&samples(&patterns(), 5), |_| false);
    let mut history = History::new(100_000);
    events.iter().for_each(|e| history.push(*e));
    let boot = 1_700_000_000_000_000;
    let text = pin_text(&history, u64::MAX, boot);
    let trace = PinTrace::parse(&text).unwrap();
    assert_eq!(
        trace.clock.unwrap().unix_ms(6_000_000_000),
        boot / 1000 + 6000
    );
    let mut tap = Tap::new();
    let mut found = Vec::new();
    for event in trace.events {
        tap.feed(event, &mut |f| found.push(f));
    }
    tap.poll(u64::MAX, &mut |f| found.push(f));
    assert_eq!(found, frames);
    assert_eq!(pin_text(&History::new(5), 0, 0), "");
    if let Some(path) = std::env::var_os("WRITE_TRACE") {
        std::fs::write(path, text).unwrap();
    }
}

#[test]
fn commands() {
    let set = |name, value: &str| {
        Ok(Command::Set {
            name,
            value: value.to_owned(),
        })
    };
    assert_eq!(parse("status\r\n"), Ok(Command::Status));
    assert_eq!(
        parse("set wifi-name My  Net "),
        set("wifi-name", "My  Net ")
    );
    assert_eq!(parse("set wifi-password "), set("wifi-password", ""));
    assert_eq!(
        parse("set mqtt-url mqtts://broker.example:8883"),
        set("mqtt-url", "mqtts://broker.example:8883")
    );
    for bad in [
        "",
        "reboot",
        "set",
        "set wifi-name",
        "set wifi-name ",
        "set color red",
        "set wifi-password short",
        "set mqtt-url http://broker.example",
        "set mqtt-url mqtts://user:secret@broker.example",
        "set wifi-name a\tb",
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
    assert!(parse(&format!("set wifi-name {}", "x".repeat(33))).is_err());
    assert!(parse(&format!("set mqtt-user {}", "x".repeat(129))).is_err());
}

#[test]
fn only_an_address_or_the_boards_own_name_is_answered() {
    let own = |host| cec_tap_core::web::is_own_host(host, "cec-tap-0a1b");
    for host in [
        "192.0.2.7",
        "192.0.2.7:80",
        "cec-tap-0a1b.local",
        "CEC-TAP-0A1B.local:80",
    ] {
        assert!(own(host), "{host}");
    }
    for host in [
        "",
        "example.com",
        "192.0.2.7.example.com",
        "cec-tap-0a1b.local.example.com",
        "cec-tap-ffff.local",
        "192.0.2.7:x",
    ] {
        assert!(!own(host), "{host}");
    }
}
