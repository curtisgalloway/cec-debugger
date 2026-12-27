// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Names, fields and JSON for a frame.
//!
//! A field is shown only when all its bytes arrived. `cec-ctl` does not check
//! lengths, and prints whatever an earlier message left behind.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use crate::{Frame, tables};

/// The CDC message's opcode, and the one of its own that the corpus names.
const CDC: u8 = 0xf8;
const CDC_HEC_SET_STATE: u8 = 0x03;

type Fields = BTreeMap<&'static str, String>;

/// The members are in the order they are written.
#[derive(Serialize)]
struct Message {
    ack: bool,
    bytes: String,
    complete: bool,
    fields: Fields,
    from: u8,
    from_name: &'static str,
    message: Option<&'static str>,
    opcode: Option<String>,
    time: Option<String>,
    to: u8,
    to_name: &'static str,
}

impl Frame {
    /// One line of JSON with the keys, order and spacing of `docs/mqtt.md`.
    /// `unix_ms` None gives "time":null.
    pub fn to_json(&self, unix_ms: Option<u64>) -> String {
        let header = self.bytes.first().copied().unwrap_or(0);
        let (from, to) = (header >> 4, header & 0xf);
        let opcode = self.bytes.get(1).copied();
        let params = self.bytes.get(2..).unwrap_or_default();
        let fields = match opcode {
            Some(opcode) if self.complete => fields(opcode, params),
            _ => Fields::new(),
        };
        let message = Message {
            ack: self.ack,
            bytes: joined(&self.bytes, ":", |b| format!("{b:02x}")),
            complete: self.complete,
            fields,
            from,
            from_name: tables::address(from).unwrap_or("Unregistered"),
            message: self.message_name(),
            opcode: opcode.map(|op| format!("0x{op:02x}")),
            time: unix_ms.map(utc),
            to,
            to_name: tables::address(to).unwrap_or("All"),
        };
        // Strings, numbers and a map with string keys cannot fail to serialize.
        ascii(&serde_json::to_string(&message).unwrap_or_default())
    }

    fn message_name(&self) -> Option<&'static str> {
        let Some(&opcode) = self.bytes.get(1) else {
            return Some("POLL");
        };
        let params = self.bytes.get(2..).unwrap_or_default();
        // cec-ctl says more once it has read a whole message's parameters.
        if self.complete && !params.is_empty() {
            if opcode == CDC && params.get(2) == Some(&CDC_HEC_SET_STATE) {
                return Some("CDC_HEC_SET_STATE");
            }
            return Some(tables::opcode(opcode).unwrap_or("UNKNOWN"));
        }
        tables::opcode(opcode)
    }
}

fn fields(opcode: u8, params: &[u8]) -> Fields {
    let mut out = Fields::new();
    let first = params.first().copied();
    let mut put = |key, value: Option<String>| {
        if let Some(value) = value {
            out.insert(key, value);
        }
    };
    let one = |names: fn(u8) -> Option<&'static str>| first.map(|v| named(v, names));
    match opcode {
        0x44 => put("ui-cmd", one(tables::ui_command)),
        0x47 if !params.is_empty() => put("name", Some(text(params))),
        0x70 | 0x82 => put("phys-addr", physical_address(params)),
        0x72 | 0x7e => put("sys-aud-status", one(tables::system_audio_status)),
        0x84 => {
            put("phys-addr", physical_address(params));
            let kind = params.get(2);
            put(
                "prim-devtype",
                kind.map(|&v| named(v, tables::primary_device_type)),
            );
        }
        0x87 => put("vendor-id", vendor_id(params)),
        0x89 if !params.is_empty() => put("vendor-specific-data", Some(data(params))),
        0x8e => put("menu-state", one(tables::menu_state)),
        0x90 => put("pwr-state", one(tables::power_state)),
        0x9e => put("cec-version", one(tables::cec_version)),
        0xa0 => {
            put("vendor-id", vendor_id(params));
            let rest = params.get(3..).filter(|rest| !rest.is_empty());
            put("vendor-specific-data", rest.map(data));
        }
        0xa6 => features(params, &mut put),
        _ => {}
    }
    out
}

/// Report Features: a version, the device types, then the RC profile and the
/// device features, each a run of bytes.
fn features(params: &[u8], put: &mut impl FnMut(&'static str, Option<String>)) {
    let mut rest = params.iter().copied();
    put(
        "cec-version",
        rest.next().map(|v| named(v, tables::cec_version)),
    );
    put(
        "all-device-types",
        rest.next().map(|v| named(v, tables::all_device_types)),
    );
    // A byte with its top bit set continues into the next one, and the last
    // byte of the run is the one shown.
    let profile = rest.find(|v| v & 0x80 == 0);
    put("rc-profile", profile.map(|v| named(v, tables::rc_profile)));
    let features = rest.find(|v| v & 0x80 == 0);
    put(
        "dev-features",
        features.map(|v| named(v, tables::device_features)),
    );
}

/// `name (0xvv)`, with the number for a name when there is none.
fn named(value: u8, names: fn(u8) -> Option<&'static str>) -> String {
    match names(value) {
        Some(name) => format!("{name} (0x{value:02x})"),
        None => format!("{value} (0x{value:02x})"),
    }
}

fn physical_address(params: &[u8]) -> Option<String> {
    let &[high, low, ..] = params else {
        return None;
    };
    Some(format!(
        "{:x}.{:x}.{:x}.{:x}",
        high >> 4,
        high & 0xf,
        low >> 4,
        low & 0xf
    ))
}

fn vendor_id(params: &[u8]) -> Option<String> {
    let &[a, b, c, ..] = params else {
        return None;
    };
    let id = u32::from_be_bytes([0, a, b, c]);
    Some(match tables::vendor(id) {
        Some(name) => format!("0x{id:06x} ({name})"),
        None => format!("0x{id:06x}, {id}"),
    })
}

fn joined(bytes: &[u8], separator: &str, one: impl Fn(&u8) -> String) -> String {
    bytes.iter().map(one).collect::<Vec<_>>().join(separator)
}

fn data(bytes: &[u8]) -> String {
    joined(bytes, " ", |b| format!("0x{b:02x}"))
}

/// A device name: up to the first NUL, with anything that is not UTF-8
/// replaced.
fn text(bytes: &[u8]) -> String {
    let name = bytes.split(|&b| b == 0).next().unwrap_or_default();
    String::from_utf8_lossy(name).into_owned()
}

/// Escapes what JSON lets through but cec-tap does not: DEL and everything past
/// ASCII, which can only be inside a string.
fn ascii(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c < '\x7f' {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            // Writing to a String cannot fail.
            let _ = write!(out, "\\u{unit:04x}");
        }
    }
    out
}

/// `2026-01-01T12:00:00.250Z`
// Every value here is far below u64::MAX / 1000, so nothing can overflow.
#[allow(clippy::arithmetic_side_effects)]
fn utc(unix_ms: u64) -> String {
    let (seconds, ms) = (unix_ms / 1000, unix_ms % 1000);
    let (days, second) = (seconds / 86_400, seconds % 86_400);
    // Count from 0000-03-01, so that a leap day ends its year. The calendar
    // repeats every 400 years, which is 146,097 days.
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153; // months since March
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z",
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}
