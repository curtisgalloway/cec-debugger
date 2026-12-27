// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Reading and writing `cec-ctl --store-pin` traces.

mod common;

use cec_decode::{Deglitcher, Edge, FrameDecoder, PinEvent, PinTrace, PinWriter};
use common::{MS, US, edges, pulses, synth};

const SIMULATED: &str = include_str!("../../../tests/data/simulated.pin");

fn parse(text: &str) -> PinTrace {
    PinTrace::parse(text).expect("a trace")
}

/// The bytes and `unix_ms` of each frame in a trace.
fn frames(trace: &PinTrace) -> Vec<(Vec<u8>, u64)> {
    let clock = trace.clock.expect("a clock");
    let mut filter = Deglitcher::new();
    let mut decoder = FrameDecoder::new();
    let mut out = Vec::new();
    for &event in &trace.events {
        let PinEvent::Edge(edge) = event else {
            panic!("lost edges");
        };
        out.extend(filter.feed(edge).and_then(|e| decoder.feed(e)));
    }
    out.extend(filter.flush().and_then(|e| decoder.feed(e)));
    out.into_iter()
        .map(|f| (f.bytes, clock.unix_ms(f.at_ns)))
        .collect()
}

#[test]
fn the_simulated_trace() {
    let trace = parse(SIMULATED);
    assert_eq!(trace.events.len(), 147);
    assert_eq!(
        trace.events[0],
        PinEvent::Edge(Edge {
            at_ns: 73_634_616_528,
            high: true
        })
    );
    // start_timeofday, plus the time since start_monotonic.
    assert_eq!(
        frames(&trace),
        [
            (vec![0x4f, 0x82, 0x10, 0x00], 1_797_567_357_140),
            (vec![0x04, 0x44, 0x41], 1_797_567_358_125),
        ]
    );
}

/// Writes edges as a live tap would, polling between them.
fn write(input: &[Edge]) -> String {
    let (mut writer, mut text) = PinWriter::new(MS / 2, 1_700_000_000_000_000, true);
    for &edge in input {
        text += &writer.poll(edge.at_ns);
        text += &writer.feed(edge, false);
    }
    text += &writer.poll(input.last().map_or(0, |e| e.at_ns) + 10 * MS);
    text
}

fn read_back(text: &str) -> Vec<Edge> {
    parse(text)
        .events
        .into_iter()
        .map(|event| match event {
            PinEvent::Edge(edge) => edge,
            PinEvent::Lost(_) => panic!("lost edges"),
        })
        .collect()
}

#[test]
fn a_written_trace_gives_back_every_edge() {
    let mut input = synth(&[0x40, 0x04], true);
    input.extend(edges(&pulses(&[0x44], true), 100 * MS));
    let got = read_back(&write(&input));
    let mut levels = vec![Edge {
        at_ns: MS / 2,
        high: true,
    }];
    levels.extend(&input);
    // One marker after each of the two frames, and nothing else added.
    let mut markers = 0;
    let mut without = Vec::new();
    for edge in got {
        if without.last().is_some_and(|l: &Edge| l.high && edge.high) {
            markers += 1;
        } else {
            without.push(edge);
        }
    }
    assert_eq!(without, levels);
    assert_eq!(markers, 2);
}

#[test]
fn the_marker_ends_the_last_data_bit() {
    let input = synth(&[0x40], true);
    let fell = input[input.len() - 2].at_ns;
    let (mut writer, _) = PinWriter::new(0, 0, true);
    for &edge in &input {
        writer.feed(edge, false);
    }
    // Not while the next bit could still come.
    assert_eq!(writer.poll(fell + 3_100 * US), "");
    let marker = writer.poll(fell + 4 * MS);
    let at = fell + 2_400 * US;
    assert_eq!(
        marker,
        format!("{}.{:09} 0x1\n", at / 1_000_000_000, at % 1_000_000_000)
    );
    assert_eq!(writer.poll(u64::MAX), "");
}

#[test]
fn ringing_neither_moves_nor_repeats_the_marker() {
    let input = synth(&[0x40], true);
    let last = input[input.len() - 1].at_ns;
    let fell = input[input.len() - 2].at_ns;
    let (mut writer, _) = PinWriter::new(0, 0, true);
    for &edge in &input {
        writer.feed(edge, false);
    }
    let bounce = |writer: &mut PinWriter, at_ns: u64| {
        writer.feed(Edge { at_ns, high: false }, false);
        writer.feed(
            Edge {
                at_ns: at_ns + 3 * US,
                high: true,
            },
            false,
        );
    };
    bounce(&mut writer, last + 300 * US);
    let marker = writer.poll(last + 5 * MS);
    let at = fell + 2_400 * US;
    assert!(marker.starts_with(&format!("0.{at:09} ")), "{marker:?}");
    bounce(&mut writer, last + 6 * MS);
    assert_eq!(writer.poll(u64::MAX), "");
}

#[test]
fn no_marker_while_the_bus_is_low() {
    let (mut writer, _) = PinWriter::new(0, 0, true);
    for &edge in synth(&[0x40], true).iter().take(5) {
        writer.feed(edge, false);
    }
    assert_eq!(writer.poll(u64::MAX), "");
}

#[test]
fn header() {
    let (_, text) = PinWriter::new(73_634_215_488, 1_797_567_352_788_970, false);
    assert_eq!(
        text,
        "# cec-ctl --store-pin\n\
         # version 2\n\
         # start_monotonic 73.634215488\n\
         # start_timeofday 1797567352.788970\n\
         # log_addr_mask 0x0000\n\
         # phys_addr f.f.f.f\n\
         73.634215488 0x0\n"
    );
    let clock = parse(&text).clock.expect("a clock");
    assert_eq!(clock.unix_ms(73_634_215_488), 1_797_567_352_788);
    assert_eq!(clock.unix_ms(74_634_215_488), 1_797_567_353_788);
    assert_eq!(clock.unix_ms(72_634_215_488), 1_797_567_351_788);
}

#[test]
fn lost_edges_round_trip() {
    let (mut writer, mut text) = PinWriter::new(0, 0, true);
    let edge = Edge {
        at_ns: MS,
        high: false,
    };
    text += &writer.feed(edge, true);
    assert!(text.ends_with("0.001000000 0x10000\n"), "{text:?}");
    assert_eq!(parse(&text).events[1], PinEvent::Lost(edge));
}

#[test]
fn lost_on_a_state_line_marks_the_next_edge() {
    let events = parse("1.0 0x10010 0xffff 0x0000\n2.0 0x1\n3.0 0x0\n").events;
    assert!(matches!(events[0], PinEvent::Lost(_)));
    assert!(matches!(events[1], PinEvent::Edge(_)));
}

#[test]
fn a_trace_with_no_header_has_no_clock() {
    assert_eq!(parse("1.5 0x0\n").clock, None);
}

fn error(text: &str) -> (usize, String) {
    let error = PinTrace::parse(text).expect_err("an error");
    assert!(
        error
            .to_string()
            .starts_with(&format!("line {}: ", error.line)),
        "{error}"
    );
    (error.line, error.reason.to_string())
}

#[test]
fn bad_numbers() {
    for line in [
        "x.5 0x1",
        "1 0x1",
        "1. 0x1",
        ".5 0x1",
        "1.x 0x1",
        "-1.5 0x1",
        "+1.5 0x1",
        "1.0000000001 0x1",
        "99999999999999999999.0 0x1",
        "99999999999.0 0x1",
        "1.5 1",
        "1.5 0xg",
        "1.5 0x+1",
        "1.5 0x100000000",
        "é.é é",
    ] {
        assert_eq!(error(&format!("1.0 0x1\n{line}\n")).0, 2, "{line}");
    }
    assert_eq!(error("# start_monotonic soon\n").0, 1);
    assert_eq!(error("# version 2\n# start_timeofday 1.x\n").0, 2);
}

#[test]
fn missing_or_extra_column() {
    assert_eq!(error("1.0 0x1\n2.0\n").0, 2);
    assert_eq!(error("1.0 0x1 0x0\n").0, 1);
}

#[test]
fn empty_file() {
    assert_eq!(error("").0, 1);
    assert_eq!(error("\n  \n").0, 1);
}

#[test]
fn crlf_line_endings() {
    let trace = parse(&SIMULATED.replace('\n', "\r\n"));
    assert_eq!(trace, parse(SIMULATED));
}
