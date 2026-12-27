// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

mod common;

use cec_decode::{Deglitcher, Edge, Frame, FrameDecoder};
use common::{MS, Pulse, START, US, decode, edges, pulses, synth};

/// Bytes, ack and complete of each frame: everything but the time.
fn summary(frames: &[Frame]) -> Vec<(Vec<u8>, bool, bool)> {
    frames
        .iter()
        .map(|f| (f.bytes.clone(), f.ack, f.complete))
        .collect()
}

fn whole(bytes: &[u8], ack: bool) -> (Vec<u8>, bool, bool) {
    (bytes.to_vec(), ack, true)
}

/// Runs edges through the glitch filter and then the decoder.
fn filtered(input: &[Edge]) -> (Vec<Frame>, u64) {
    let mut filter = Deglitcher::new();
    let mut passed: Vec<Edge> = input.iter().filter_map(|&e| filter.feed(e)).collect();
    passed.extend(filter.flush());
    (decode(&passed), filter.removed())
}

fn check(bytes: &[u8], ack: bool) {
    assert_eq!(
        summary(&decode(&synth(bytes, ack))),
        [whole(bytes, ack)],
        "{bytes:02x?}"
    );
}

#[test]
fn directed_acked() {
    check(&[0x40, 0x04], true);
}

#[test]
fn directed_refused() {
    check(&[0x40, 0x04], false);
}

#[test]
fn broadcast_acked() {
    check(&[0x4f, 0x36], true);
}

#[test]
fn broadcast_refused() {
    check(&[0x4f, 0x36], false);
}

#[test]
fn one_byte_poll() {
    check(&[0x44], true);
    check(&[0x44], false);
}

#[test]
fn frame_time_is_the_end_of_the_last_byte() {
    let input = synth(&[0x40, 0x04], true);
    assert_eq!(decode(&input)[0].at_ns, input.last().unwrap().at_ns);
}

/// Adds a bounce of `width` after every rising edge.
fn ringing(input: &[Edge], width: u64) -> Vec<Edge> {
    let mut out = Vec::new();
    for &edge in input {
        out.push(edge);
        if edge.high {
            out.push(Edge {
                at_ns: edge.at_ns + width,
                high: false,
            });
            out.push(Edge {
                at_ns: edge.at_ns + 2 * width,
                high: true,
            });
        }
    }
    out
}

#[test]
fn ringing_gives_the_same_frames_as_clean_edges() {
    let clean = synth(&[0x4f, 0x82, 0x10, 0x00], true);
    let want = summary(&filtered(&clean).0);
    assert_eq!(want, [whole(&[0x4f, 0x82, 0x10, 0x00], true)]);
    for width in [3 * US, 55 * US] {
        let (frames, removed) = filtered(&ringing(&clean, width));
        assert_eq!(summary(&frames), want, "{width} ns");
        assert_eq!(removed, clean.len() as u64 / 2, "{width} ns");
    }
}

fn through_filter(width: u64) -> (Vec<Edge>, u64) {
    let input = [(MS, false), (2 * MS, true), (2 * MS + width, false)];
    let mut filter = Deglitcher::new();
    let mut out: Vec<Edge> = input
        .iter()
        .filter_map(|&(at_ns, high)| filter.feed(Edge { at_ns, high }))
        .collect();
    out.extend(filter.flush());
    (out, filter.removed())
}

#[test]
fn pulse_of_100_us_is_kept() {
    let (out, removed) = through_filter(100 * US);
    assert_eq!((out.len(), removed), (3, 0));
}

#[test]
fn pulse_of_99_us_is_removed() {
    let (out, removed) = through_filter(99 * US);
    assert_eq!((out.len(), removed), (1, 1));
}

#[test]
fn repeated_levels_are_ignored_by_the_filter() {
    let mut filter = Deglitcher::new();
    let low = Edge {
        at_ns: MS,
        high: false,
    };
    assert_eq!(filter.feed(low), None);
    assert_eq!(
        filter.feed(Edge {
            at_ns: 2 * MS,
            ..low
        }),
        None
    );
    assert_eq!(filter.flush(), Some(low));
    assert_eq!(
        filter.feed(Edge {
            at_ns: 3 * MS,
            ..low
        }),
        None
    );
    assert_eq!(filter.flush(), None);
}

/// Decodes the poll 40 with one of its pulses replaced. Pulse 0 is the start
/// bit, 1 to 8 are the data bits, 9 is end-of-message and 10 is acknowledge.
fn with_pulse(index: usize, pulse: Pulse) -> Vec<Vec<u8>> {
    let mut all = pulses(&[0x40], true);
    all[index] = pulse;
    decode(&edges(&all, MS))
        .into_iter()
        .map(|f| f.bytes)
        .collect()
}

#[test]
fn start_low_of_3_ms_to_4_25_ms() {
    assert_eq!(with_pulse(0, (3 * MS, START.1)), [[0x40]]);
    assert!(with_pulse(0, (3 * MS - 1, START.1)).is_empty());
    assert_eq!(with_pulse(0, (4_250 * US, START.1)), [[0x40]]);
    assert!(with_pulse(0, (4_250 * US + 1, START.1)).is_empty());
}

#[test]
fn start_period_of_at_most_5_1_ms() {
    assert_eq!(with_pulse(0, (START.0, 5_100 * US)), [[0x40]]);
    assert!(with_pulse(0, (START.0, 5_100 * US + 1)).is_empty());
}

#[test]
fn data_low_of_at_most_2_4_ms() {
    assert_eq!(with_pulse(3, (2_400 * US, 2_500 * US)), [[0x40]]);
    assert!(with_pulse(3, (2_400 * US + 1, 2_500 * US)).is_empty());
}

#[test]
fn data_period_of_at_most_3_1_ms() {
    assert_eq!(with_pulse(3, (1_500 * US, 3_100 * US)), [[0x40]]);
    assert!(with_pulse(3, (1_500 * US, 3_100 * US + 1)).is_empty());
}

#[test]
fn low_under_0_95_ms_is_a_one() {
    assert_eq!(with_pulse(1, (950 * US - 1, 2_400 * US)), [[0xc0]]);
    assert_eq!(with_pulse(1, (950 * US, 2_400 * US)), [[0x40]]);
}

#[test]
fn truncated_in_the_second_byte() {
    let all = pulses(&[0x40, 0x04], true);
    let frames = decode(&edges(&all[..15], MS));
    assert_eq!(summary(&frames), [(vec![0x40], true, false)]);
}

#[test]
fn start_bit_mid_frame() {
    let mut all = pulses(&[0x40, 0x04], true);
    all.truncate(15);
    all.extend(pulses(&[0x4f, 0x36], true));
    assert_eq!(
        summary(&decode(&edges(&all, MS))),
        [(vec![0x40], true, false), whole(&[0x4f, 0x36], true)]
    );
}

#[test]
fn seventeenth_byte_ends_the_frame() {
    let long: Vec<u8> = (0..17).map(|n| 0x40 + n).collect();
    let mut all = pulses(&long, true);
    all.extend(pulses(&[0x44], true));
    assert_eq!(
        summary(&decode(&edges(&all, MS))),
        [(long[..16].to_vec(), true, false), whole(&[0x44], true)]
    );
}

#[test]
fn sixteen_bytes_are_complete() {
    check(&[0x40; 16], true);
}

#[test]
fn complete_frame_is_reported_within_100_us() {
    let input = synth(&[0x40, 0x04], true);
    let mut filter = Deglitcher::new();
    let mut decoder = FrameDecoder::new();
    for &edge in &input {
        let early = filter.feed(edge).and_then(|e| decoder.feed(e));
        assert_eq!(early, None);
    }
    let rose = input.last().unwrap().at_ns;
    assert_eq!(filter.poll(rose + 100 * US - 1), None);
    let frame = filter
        .poll(rose + 100 * US)
        .and_then(|e| decoder.feed(e))
        .expect("a frame");
    assert_eq!(summary(&[frame]), [whole(&[0x40, 0x04], true)]);
}

#[test]
fn poll_abandons_a_frame_gone_quiet() {
    let all = pulses(&[0x40, 0x04], true);
    let input = edges(&all[..11], MS);
    let mut decoder = FrameDecoder::new();
    assert!(input.iter().all(|&e| decoder.feed(e).is_none()));
    let fell = input[input.len() - 2].at_ns;
    assert_eq!(decoder.poll(fell + 3_100 * US), None);
    let frame = decoder.poll(fell + 4 * MS).expect("a frame");
    assert_eq!(summary(&[frame]), [(vec![0x40], true, false)]);
    assert_eq!(decoder.poll(u64::MAX), None);
}

#[test]
fn trace_starting_mid_frame() {
    let mut input = synth(&[0x40, 0x04], true).split_off(7);
    assert!(decode(&input).is_empty());
    input.extend(edges(&pulses(&[0x4f, 0x36], true), 200 * MS));
    assert_eq!(summary(&decode(&input)), [whole(&[0x4f, 0x36], true)]);
}

#[test]
fn lost_edges_never_join_two_frames() {
    let input = synth(&[0x40, 0x04], true);
    let mut decoder = FrameDecoder::new();
    assert!(input[..30].iter().all(|&e| decoder.feed(e).is_none()));
    let partial = decoder.lost().expect("the first byte");
    assert_eq!(summary(&[partial]), [(vec![0x40], true, false)]);
    assert!(input[30..].iter().all(|&e| decoder.feed(e).is_none()));
    let next: Vec<Frame> = edges(&pulses(&[0x44], true), 200 * MS)
        .iter()
        .filter_map(|&e| decoder.feed(e))
        .collect();
    assert_eq!(summary(&next), [whole(&[0x44], true)]);
}

#[test]
fn bus_held_low() {
    let low = Edge {
        at_ns: MS,
        high: false,
    };
    assert!(decode(&[low]).is_empty());
    let late = Edge {
        at_ns: 1_000 * MS,
        high: true,
    };
    assert!(decode(&[low, late]).is_empty());
}

#[test]
fn timestamps_going_backward() {
    let mut input = synth(&[0x40, 0x04], true);
    let times: Vec<u64> = input.iter().rev().map(|e| e.at_ns).collect();
    for (edge, at_ns) in input.iter_mut().zip(times) {
        edge.at_ns = at_ns;
    }
    assert!(decode(&input).is_empty());
    assert!(filtered(&input).0.is_empty());
}
