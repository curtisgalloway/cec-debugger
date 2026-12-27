// SPDX-FileCopyrightText: 2026 Curtis Galloway
// SPDX-License-Identifier: Apache-2.0

//! Decodes a saved `.pin` trace, one JSON object a line.

#![forbid(unsafe_code)]

use std::io::{self, BufWriter, ErrorKind, Write};
use std::process::ExitCode;

use cec_decode::{Deglitcher, Frame, FrameDecoder, PinEvent, PinTrace};

const USAGE: &str = "usage: cec-decode-cli TRACE [--raw]";
const HELP: &str = "\
Decodes a trace saved by cec-tap record (or cec-ctl --store-pin).

usage: cec-decode-cli TRACE [--raw]

  TRACE      the .pin file
  --raw      keep pulses under 100 us; they are removed as ringing otherwise
  --help     show this help
  --version  show the version

One JSON object per CEC frame goes to stdout, as cec-tap publish sends it. The
number of glitches removed goes to stderr.

Exit status: 0 on success, 2 for a usage error or a file that cannot be read.
";
const EXIT_USAGE: u8 = 2;

fn main() -> ExitCode {
    let mut traces = Vec::new();
    let mut raw = false;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--help" | "-h") => return print(HELP),
            Some("--version") => {
                return print(concat!("cec-decode-cli ", env!("CARGO_PKG_VERSION"), "\n"));
            }
            Some("--raw") => raw = true,
            Some(flag) if flag.starts_with('-') => {
                return fail(&format!("unknown option {flag}\n{USAGE}"));
            }
            _ => traces.push(arg),
        }
    }
    let [path] = traces.as_slice() else {
        return fail(USAGE);
    };
    let name = path.to_string_lossy();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => return fail(&format!("cannot read {name}: {error}")),
    };
    let trace = match PinTrace::parse(&text) {
        Ok(trace) => trace,
        Err(error) => return fail(&format!("{name}: {error}")),
    };
    let mut out = BufWriter::new(io::stdout().lock());
    match decode(&trace, raw, &mut out).and_then(|removed| out.flush().map(|()| removed)) {
        Ok(removed) => {
            if !raw {
                report(&format!("removed {removed} pulses shorter than 100 us"));
            }
            ExitCode::SUCCESS
        }
        Err(error) => written(&error),
    }
}

/// Writes every frame in the trace; returns the number of glitches removed.
fn decode(trace: &PinTrace, raw: bool, out: &mut impl Write) -> io::Result<u64> {
    let mut filter = Deglitcher::new();
    let mut decoder = FrameDecoder::new();
    let mut emit = |frame: Option<Frame>| match frame {
        Some(frame) => {
            let time = trace.clock.map(|clock| clock.unix_ms(frame.at_ns));
            writeln!(out, "{}", frame.to_json(time))
        }
        None => Ok(()),
    };
    for &event in &trace.events {
        let edge = match event {
            PinEvent::Edge(edge) => edge,
            PinEvent::Lost(edge) => {
                // The held edge came before the gap.
                emit(filter.flush().and_then(|e| decoder.feed(e)))?;
                emit(decoder.lost())?;
                edge
            }
        };
        let passed = if raw { Some(edge) } else { filter.feed(edge) };
        emit(passed.and_then(|e| decoder.feed(e)))?;
    }
    emit(filter.flush().and_then(|e| decoder.feed(e)))?;
    emit(decoder.poll(u64::MAX))?;
    Ok(filter.removed())
}

fn print(text: &str) -> ExitCode {
    match io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => written(&error),
    }
}

/// The status after a failed write. A reader that has had enough is no error.
fn written(error: &io::Error) -> ExitCode {
    if error.kind() == ErrorKind::BrokenPipe {
        return ExitCode::SUCCESS;
    }
    fail(&format!("cannot write: {error}"))
}

fn report(message: &str) {
    // If stderr is gone there is nowhere left to say so.
    let _ = writeln!(io::stderr(), "cec-decode-cli: {message}");
}

fn fail(message: &str) -> ExitCode {
    report(message);
    ExitCode::from(EXIT_USAGE)
}
