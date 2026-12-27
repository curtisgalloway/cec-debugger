<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# CEC decoder (board step 1) implementation plan

> **For agentic workers:** use superpowers:subagent-driven-development or
> superpowers:executing-plans to work through this task by task.

**Goal:** a Rust library that turns CEC edges into the Pi tap's JSON frames, and a
command that runs it on a saved `.pin` file.

**Architecture:** `cec-decode` is a library with no hardware access and no clock.
Edges go through `Deglitcher`, then `FrameDecoder`, then `describe` for names and
JSON. `cec-decode-cli` reads a file and prints one JSON object per line. The
reference is `cec-ctl` through `files/cec-tap`, captured in `corpus.jsonl`.

**Tech stack:** Rust edition 2024, stable. `serde` and `serde_json` only.

**Spec:** [2026-12-24-cec-tap-board-design.md](../specs/2026-12-24-cec-tap-board-design.md),
step 1. Steps 2 to 6 get their own plans once this one is proven.

## Global constraints

- Do not read or copy `cec-ctl` or kernel source, including `module/` here. Use
  `corpus.jsonl` and the rules below. The crates are Apache 2.0 with two-line
  SPDX headers.
- The real capture (`cache/trace4.pin` in the main checkout) and anything decoded
  from it is never committed, quoted in a commit or put in a test.
- No panics on any input: no `unwrap`, indexing or unchecked arithmetic on input
  data. `#![forbid(unsafe_code)]`.
- Timestamps are `u64` nanoseconds. No floating point.
- Gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test`, all run in `firmware/`.
- American spellings. Stage files by name.

## Decoding rules

Checked with a prototype on the real capture: all 79 complete frames `cec-ctl`
finds, in order, plus 5 more well-formed ones it drops after a glitch.

| Rule | Value |
| --- | --- |
| Glitch | a pulse under 100 µs; both its edges are removed |
| Start bit | low 3.0 to 4.25 ms; period at most 5.1 ms |
| Data bit | low up to 2.4 ms; period at most 3.1 ms; 1 if low is under 0.95 ms, else 0 |
| Byte | 8 bits high first, then end-of-message (1 = last byte), then acknowledge |
| `ack` | acknowledge bit is 0; reversed when the first byte's low half is 15 |

- A period is falling edge to falling edge. One that is too long, or a low that
  fits neither kind of bit, ends the current frame as incomplete and waits for a
  start bit.
- A start bit in the middle of a frame ends that frame as incomplete and begins a
  new one.
- An incomplete frame is reported only if it has at least one whole byte.
- A frame is complete at the rising edge of its last acknowledge bit. There is no
  need to wait for the bus to go quiet.
- A 17th byte ends the frame as incomplete, so noise cannot grow it forever.

## Review focus

1. A trace that starts mid-frame: no frame until the first start bit.
2. A malformed `.pin` file: an error naming the line, not a panic or bad frames.
3. Edges lost mid-frame: that frame is incomplete, never joined to the next one.
4. A bus held low, or timestamps that go backward: no frame and no panic.
5. A device name with control characters, quotes or invalid UTF-8: valid JSON.

---

### Task 1: Reference output

**Files:** create `tests/reference.py`, `tests/data/corpus.jsonl`.

- [ ] `python3 tests/reference.py corpus` in the build VM writes 1,121 lines and
      exits 0. It fails by itself if `cec-ctl` misreads an invented frame.
- [ ] Commit.

### Task 2: Edges to frames

**Files:** create `firmware/Cargo.toml` (workspace), `firmware/.gitignore`
(`target/`), `firmware/cec-decode/{Cargo.toml,src/lib.rs,src/deglitch.rs,src/frame.rs}`,
`firmware/cec-decode/tests/{common/mod.rs,frames.rs}`.

**Produces:**

```rust
pub struct Edge { pub at_ns: u64, pub high: bool }           // Copy
pub struct Frame { pub at_ns: u64, pub bytes: Vec<u8>, pub ack: bool, pub complete: bool }

impl Deglitcher {
    pub fn new() -> Self;
    pub fn feed(&mut self, edge: Edge) -> Option<Edge>;      // repeated levels are ignored
    pub fn poll(&mut self, now_ns: u64) -> Option<Edge>;     // releases an edge held 100 us
    pub fn flush(&mut self) -> Option<Edge>;
    pub fn removed(&self) -> u64;                            // glitches removed
}
impl FrameDecoder {
    pub fn new() -> Self;
    pub fn feed(&mut self, edge: Edge) -> Option<Frame>;
    pub fn poll(&mut self, now_ns: u64) -> Option<Frame>;    // abandons a frame gone quiet
    pub fn lost(&mut self) -> Option<Frame>;                 // edges were lost: abandon, wait for a start bit
}
```

`Frame::at_ns` is the time of the edge that ended the frame's last whole byte.
`tests/common/mod.rs` holds `synth(bytes, ack) -> Vec<Edge>` with nominal timing
(start 3.7/4.5 ms, 1 = 0.6/2.4 ms, 0 = 1.5/2.4 ms) and lower-level pulse helpers.

- [ ] Write failing tests, each named for its case:
  - `[0x40, 0x04]` acked, and refused; broadcast `[0x4f, 0x36]` acked, and refused;
    a one-byte poll
  - 3 µs and 55 µs ringing on every rising edge gives the same frames as clean edges
  - a 100 µs pulse is kept; a 99 µs pulse is removed
  - each limit in the table, one value just inside and one just outside
  - truncated in the second byte: `[0x40]`, `complete: false`
  - a start bit mid-frame: the incomplete frame, then the whole new one
  - 17 bytes: 16 bytes, incomplete, then the next frame decodes
  - complete frame reported by `feed` or `poll` within 100 µs of its last rising edge
  - Review focus 1, 3 and 4
- [ ] Run them and see them fail, implement, run all gates, commit.

### Task 3: Names, fields and JSON

**Files:** create `firmware/cec-decode/src/{describe.rs,tables.rs}`,
`firmware/cec-decode/tests/corpus.rs`.

**Produces:**

```rust
impl Frame {
    /// One line of JSON with the keys, order and spacing of docs/mqtt.md.
    /// `unix_ms` None gives "time":null.
    pub fn to_json(&self, unix_ms: Option<u64>) -> String;
}
```

- Tables (addresses, opcodes, vendors, named values) come from `corpus.jsonl`.
- Decode `fields` for these opcodes only: 0x44, 0x47, 0x70, 0x72, 0x7e, 0x82, 0x84,
  0x87, 0x89, 0x8e, 0x90, 0x9e, 0xa0, 0xa6. Any other opcode gives `{}`.
- In 0xa6, a profile or features byte with its top bit set continues into the next
  byte, and the last byte of the run is the one shown.
- An incomplete frame has empty `fields` but keeps its `message` name.

- [ ] Write failing tests:
  - every corpus line: `synth` its bytes, decode, compare every key except `time`.
    For opcodes not in the list above expect `fields` to be `{}` instead. Report
    the first ten differences and the total.
  - the exact string for `5f:84:20:00:05` in docs/mqtt.md, with its `time`
  - `time` null when there is no clock; Review focus 5
- [ ] Run them and see them fail, implement, run all gates, commit.

### Task 4: `.pin` files

**Files:** create `firmware/cec-decode/src/pin.rs`, `firmware/cec-decode/tests/pin.rs`.

**Produces:**

```rust
pub enum PinEvent { Edge(Edge), Lost(Edge) }                 // Lost: edges missing before this one
pub struct PinTrace { pub events: Vec<PinEvent>, pub clock: Option<PinClock> }
impl PinTrace { pub fn parse(text: &str) -> Result<PinTrace, PinError>; }  // PinError: line number and reason
impl PinClock { pub fn unix_ms(&self, at_ns: u64) -> u64; }  // from start_monotonic, start_timeofday

impl PinWriter {
    pub fn new(start_ns: u64, start_unix_us: u64, high: bool) -> (Self, String); // header and first level
    pub fn feed(&mut self, edge: Edge, lost: bool) -> String;
    pub fn poll(&mut self, now_ns: u64) -> String;           // the end-of-bit marker when due
}
```

- `tests/data/simulated.pin` shows the format: `seconds 0xEVENT`, event 0 low,
  1 high, 0x10 a state line with extra columns, 0x10000 set when edges were lost.
- The writer passes raw edges through unfiltered. It adds the end-of-bit marker (a
  repeated `0x1`) by the rule in `Deglitcher.end_of_bit` in `files/cec-tap`,
  measured from the last pulse that is not a glitch, once per quiet period.

- [ ] Write failing tests: `simulated.pin` gives `4f:82:10:00` and `04:44:41` with
  times from its header; parse of a written trace gives back every edge; the marker
  lands 2.4 ms after the last data bit's falling edge; a lost flag round-trips;
  Review focus 2 with a bad number, a missing column, an empty file and CRLF line
  endings (CRLF is accepted; an empty file is an error).
- [ ] Run them and see them fail, implement, run all gates, commit.

### Task 5: Command and comparison

**Files:** create `firmware/cec-decode-cli/{Cargo.toml,src/main.rs,tests/cli.rs}`,
`tests/compare_decoders.py`; modify `docs/testing.md`.

- `cec-decode-cli TRACE [--raw]` prints JSON lines to stdout and the number of
  glitches removed to stderr. `--raw` skips the filter. `--help` and `--version`
  work. Exit 0 on success, 2 for a usage error or unreadable or malformed file,
  with the message on stderr. A closed output pipe is not an error.
- `tests/compare_decoders.py TRACE EXPECTED.jsonl` runs the command and compares it
  with the output of `tests/reference.py expected TRACE`. It passes when every complete
  reference frame appears in order with all keys but `time` equal. It prints counts
  only, never frames, unless given `--show`. A missing trace is reported as
  skipped, exit 0.

- [ ] Write failing command tests: `simulated.pin` gives two lines; missing file and
  malformed file exit 2 with a message; `--raw` works.
- [ ] Implement, run all gates.
- [ ] Compare `simulated.pin` (2 of 2) and the real capture (79 of 79, 5 extra).
- [ ] Have the build VM's `cec-tap decode` read a trace written by `PinWriter`
  and find the same frames, including the last one.
- [ ] Record the results in `docs/testing.md`, as counts only. Commit.
