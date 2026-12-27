// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Names, fields and JSON, checked against `corpus.jsonl`: invented frames as
//! `cec-ctl` decodes them.

mod common;

use cec_decode::Frame;
use common::{decode, synth};
use serde_json::{Value, json};

const CORPUS: &str = include_str!("../../../tests/data/corpus.jsonl");
/// The opcodes whose fields are decoded.
const WITH_FIELDS: [&str; 14] = [
    "0x44", "0x47", "0x70", "0x72", "0x7e", "0x82", "0x84", "0x87", "0x89", "0x8e", "0x90", "0x9e",
    "0xa0", "0xa6",
];

fn frame(bytes: &[u8]) -> Frame {
    Frame {
        at_ns: 0,
        bytes: bytes.to_vec(),
        ack: true,
        complete: true,
    }
}

fn parsed(frame: &Frame) -> Value {
    serde_json::from_str(&frame.to_json(None)).expect("valid JSON")
}

fn fields(bytes: &[u8]) -> Value {
    parsed(&frame(bytes))["fields"].clone()
}

#[test]
fn every_corpus_line() {
    let mut differences = Vec::new();
    let mut lines = 0;
    for line in CORPUS.lines() {
        lines += 1;
        let mut want: Value = serde_json::from_str(line).expect("corpus line");
        let bytes: Vec<u8> = want["bytes"]
            .as_str()
            .expect("bytes")
            .split(':')
            .map(|b| u8::from_str_radix(b, 16).expect("hex"))
            .collect();
        let opcode = want["opcode"].as_str().unwrap_or("");
        if !WITH_FIELDS.contains(&opcode) {
            want["fields"] = json!({});
        }
        let frames = decode(&synth(&bytes, want["ack"].as_bool().expect("ack")));
        let got = match frames.as_slice() {
            [one] => {
                let mut got = parsed(one);
                got.as_object_mut().expect("object").remove("time");
                got
            }
            other => json!(format!("{} frames", other.len())),
        };
        if got != want {
            differences.push(format!("want {want}\n got {got}"));
        }
    }
    assert_eq!(lines, 1121);
    assert!(
        differences.is_empty(),
        "{} differences; the first ten:\n{}",
        differences.len(),
        differences[..differences.len().min(10)].join("\n")
    );
}

#[test]
fn the_documented_example_exactly() {
    let want = concat!(
        r#"{"ack":true,"bytes":"4f:84:31:00:04","complete":true,"#,
        r#""fields":{"phys-addr":"3.1.0.0","prim-devtype":"playback (0x04)"},"#,
        r#""from":4,"from_name":"Playback Device 1","message":"REPORT_PHYSICAL_ADDR","#,
        r#""opcode":"0x84","time":"2026-01-01T12:00:00.250Z","to":15,"to_name":"All"}"#
    );
    assert!(include_str!("../../../docs/mqtt.md").contains(want));
    let frame = frame(&[0x4f, 0x84, 0x31, 0x00, 0x04]);
    assert_eq!(frame.to_json(Some(1_767_268_800_250)), want);
}

#[test]
fn dates() {
    let time = |ms| {
        let json = frame(&[0x40]).to_json(Some(ms));
        serde_json::from_str::<Value>(&json).expect("valid JSON")["time"].clone()
    };
    assert_eq!(time(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(time(951_782_400_001), "2000-02-29T00:00:00.001Z");
    assert_eq!(time(4_107_542_399_999), "2100-02-28T23:59:59.999Z");
    assert!(time(u64::MAX).is_string());
}

#[test]
fn no_clock_gives_a_null_time() {
    assert!(frame(&[0x40]).to_json(None).contains(r#""time":null"#));
}

#[test]
fn device_names_stay_valid_json() {
    for (name, want) in [
        (&b"a\"b\\c"[..], "a\"b\\c"),
        (b"\x01\x1f\n\x7f", "\u{1}\u{1f}\n\u{7f}"),
        (b"ok\0hidden", "ok"),
        (b"\xff\xfe!", "\u{fffd}\u{fffd}!"),
        ("é€😀".as_bytes(), "é€😀"),
    ] {
        let mut bytes = vec![0x40, 0x47];
        bytes.extend(name);
        let json = frame(&bytes).to_json(None);
        // As cec-tap writes it: nothing but printable ASCII.
        assert!(json.bytes().all(|b| (0x20..0x7f).contains(&b)), "{json:?}");
        assert_eq!(fields(&bytes), json!({ "name": want }), "{name:02x?}");
    }
}

#[test]
fn a_field_needs_all_its_bytes() {
    assert_eq!(fields(&[0x4f, 0x82, 0x10]), json!({}));
    assert_eq!(fields(&[0x4f, 0x87, 0x00, 0x00]), json!({}));
    assert_eq!(
        fields(&[0x4f, 0x84, 0x20, 0x00]),
        json!({ "phys-addr": "2.0.0.0" })
    );
    assert_eq!(
        fields(&[0x4f, 0xa0, 0x00, 0x00, 0xf0]),
        json!({ "vendor-id": "0x0000f0 (Samsung)" })
    );
    // A run of rc-profile bytes that never ends.
    assert_eq!(
        fields(&[0x4f, 0xa6, 0x06, 0x10, 0x82, 0x82]),
        json!({ "cec-version": "version-2-0 (0x06)", "all-device-types": "playback (0x10)" })
    );
}

#[test]
fn rc_profiles_the_corpus_lacks() {
    for (byte, want) in [(0x06, "tv-profile-2 (0x06)"), (0x0e, "tv-profile-4 (0x0e)")] {
        let got = fields(&[0x4f, 0xa6, 0x06, 0x10, byte, 0x00]);
        assert_eq!(got["rc-profile"], want);
    }
}

#[test]
fn incomplete_frame_has_its_name_and_no_fields() {
    for (bytes, message) in [
        (&[0x4f, 0x82, 0x10, 0x00][..], json!("ACTIVE_SOURCE")),
        (&[0x4f, 0x01, 0x10], json!(null)),
        (&[0x4f, 0xf8, 0x10, 0x00, 0x03], json!("CDC_MESSAGE")),
    ] {
        let mut broken = frame(bytes);
        broken.complete = false;
        let got = parsed(&broken);
        assert_eq!(got["message"], message);
        assert_eq!(got["fields"], json!({}));
        assert_eq!(got["complete"], false);
    }
}

#[test]
fn a_frame_with_no_bytes_does_not_panic() {
    assert!(parsed(&frame(&[])).is_object());
}
