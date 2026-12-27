// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! The command, run as a user runs it.

use std::fmt::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const SIMULATED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/simulated.pin"
);

fn command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cec-decode-cli"))
}

fn run(args: &[&str]) -> Output {
    command().args(args).output().expect("the command runs")
}

fn lines(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON"))
        .collect()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn trace_file(name: &str, text: &[u8]) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, text).expect("a scratch file");
    path.to_str().expect("a UTF-8 path").to_owned()
}

/// A trace of the poll 0x44, sent `count` times, every rising edge ringing.
fn polls(count: u64) -> String {
    let mut text = String::new();
    let mut now_us = 1_000_000;
    let mut edge = |at_us: u64, level: u8| {
        let _ = writeln!(
            text,
            "{}.{:06} 0x{level}",
            at_us / 1_000_000,
            at_us % 1_000_000
        );
    };
    for _ in 0..count {
        // Start bit, 0x44, end-of-message, acknowledge.
        let lows = [3700, 1500, 600, 1500, 1500, 1500, 600, 1500, 1500, 600, 600];
        for (i, low) in lows.into_iter().enumerate() {
            edge(now_us, 0);
            edge(now_us + low, 1);
            edge(now_us + low + 3, 0);
            edge(now_us + low + 6, 1);
            now_us += if i == 0 { 4500 } else { 2400 };
        }
        now_us += 50_000;
    }
    text
}

fn assert_usage_error(args: &[&str], message: &str) {
    let output = run(args);
    assert_eq!(output.status.code(), Some(2), "{args:?}");
    assert!(output.stdout.is_empty(), "{args:?}");
    assert!(stderr(&output).contains(message), "{}", stderr(&output));
}

#[test]
fn the_simulated_trace() {
    let output = run(&[SIMULATED]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let frames = lines(&output);
    let bytes: Vec<&str> = frames.iter().filter_map(|f| f["bytes"].as_str()).collect();
    assert_eq!(bytes, ["4f:82:10:00", "04:44:41"]);
    assert_eq!(frames[0]["time"], "2026-12-18T04:15:57.140Z");
    assert!(
        stderr(&output).contains("removed 0 "),
        "{}",
        stderr(&output)
    );
}

#[test]
fn raw_skips_the_filter() {
    let trace = trace_file("ringing.pin", polls(1).as_bytes());
    let filtered = run(&[&trace]);
    assert_eq!(lines(&filtered).len(), 1);
    assert_eq!(lines(&filtered)[0]["time"], Value::Null);
    assert!(
        stderr(&filtered).contains("removed 11 "),
        "{}",
        stderr(&filtered)
    );
    let raw = run(&["--raw", &trace]);
    assert_eq!(raw.status.code(), Some(0));
    assert_ne!(lines(&raw), lines(&filtered));
    assert_eq!(stderr(&raw), "");
}

#[test]
fn lost_edges_split_a_frame() {
    // The poll is lost half way through, so its two halves are not joined.
    let text = polls(1);
    let mut rows: Vec<String> = text.lines().map(str::to_owned).collect();
    rows[22] = rows[22].replace("0x", "0x1000");
    let trace = trace_file("lost.pin", rows.join("\n").as_bytes());
    let output = run(&[&trace]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(lines(&output), [] as [Value; 0]);
}

#[test]
fn missing_file() {
    assert_usage_error(&["/nonexistent/x.pin"], "/nonexistent/x.pin");
}

#[test]
fn malformed_file() {
    let trace = trace_file("bad.pin", b"1.0 0x1\nnot a trace\n");
    assert_usage_error(&[&trace], "line 2");
    let empty = trace_file("empty.pin", b"");
    assert_usage_error(&[&empty], "empty");
    let binary = trace_file("binary.pin", b"\x89PNG\r\n\x1a\n\xff");
    assert_usage_error(&[&binary], "binary.pin");
}

#[test]
fn bad_usage() {
    assert_usage_error(&[], "usage");
    assert_usage_error(&["--nope", SIMULATED], "--nope");
    assert_usage_error(&[SIMULATED, SIMULATED], "usage");
}

#[test]
fn help_and_version() {
    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("--raw"));
    let version = run(&["--version"]);
    assert_eq!(version.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        format!("cec-decode-cli {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn closed_output_pipe() {
    // Far more output than a pipe holds.
    let trace = trace_file("long.pin", polls(2_000).as_bytes());
    let mut child = command()
        .arg(trace)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the command runs");
    drop(child.stdout.take());
    let output = child.wait_with_output().expect("the command ends");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(!stderr(&output).contains("panic"), "{}", stderr(&output));
}
