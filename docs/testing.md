<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# What has been tested

The commands named here are described in the [README](../README.md).

`boot-test` runs this image's own kernel, driver, udev rules, `cec-ctl` and
`cec-tap` in QEMU with the Zero 2 W device tree. Simulated CEC frames decode
live and from the saved trace, and the driver never pulls the simulated bus low.

On the Pi (2026-12-21), with the tap in a TV's spare HDMI port: the image
flashed and booted, `doctor` passed, and a 30-second `record` while switching
inputs captured a real bus with a TV, a playback device and an audio system.
Before the TV came on, bits measured 0.61 + 1.82 ms and 1.51 + 0.92 ms, within
a few µs of the CEC nominal values. A read-only poll of the GPIO level register,
bypassing the driver, saw the same short-pulse rate as the driver did, so the
ringing is on the wire, not in the driver. With the filter, `decode` recovered
38 messages with no unknown frames.

`watch` was then checked in the build VM by replaying that trace at its own
pace through a stand-in for the monitoring `cec-ctl`: the same 38 messages
appeared as they happened, and Ctrl-C exited with status 0 and left no
processes behind.

`publish` was checked in the build VM against a local Mosquitto broker with a
password login, replaying the same 30-second capture through the stand-in: all
81 frames the analyzer printed (the 38 messages plus polls, frames with no
fields, and two that broke off) arrived as JSON, over TLS with a self-signed
certificate and without TLS. It also behaved correctly with a wrong password,
an untrusted certificate, and a broker that came up late (it logged the count of
dropped frames), and it ran with the unit's hardening settings applied.
`boot-test` checks that the image has the service enabled, `paho-mqtt` working,
no config file, and that `publish` without a config exits with status 3.

The steps in [mqtt.md](mqtt.md) were run as written on a copy of the image,
booted four times in the emulator (2026-12-30), with no broker. After Turn it off
and Turn it on, the service started at the next boot. With the config file
removed, the next boot skipped it.

The Rust decoder in `firmware/` (2026-12-26) is checked by `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings` and `cargo test`, run there. The
tests decode all 1,121 invented frames in `tests/data/corpus.jsonl` as
`cec-ctl` does, apart from the fields of opcodes the decoder does not read.
`tests/compare_decoders.py` then compared it with `cec-ctl` on whole traces.
Every complete frame `cec-ctl` found appeared in order with all keys but `time`
equal:

| Trace | Matched | Extra complete frames | Incomplete, decoder and `cec-ctl` |
| --- | --- | --- | --- |
| `tests/data/simulated.pin` | 2 of 2 | 0 | 0 and 0 |
| The 30-second capture from the Pi | 79 of 79 | 5 | 2 and 2 |

In the build VM, `cec-tap decode` also read a trace of invented frames written
by the library's `PinWriter`, and found all of them, including the last. The
Rust decoder has not run against a live bus. With a
message too short for a field it leaves the field out, where `cec-ctl` prints
bytes left over from an earlier message, and it names only one CDC sub-message.

Not tested: `publish` on the Pi against a real broker, `watch` against the live bus, the tap wired inline instead of on a
spare port, and buses other than this one.

## The XIAO firmware

The self-check of the [XIAO firmware](board.md) passed on 2026-12-29 on an
ESP32-C6-DevKitM-1, which has the XIAO's chip on a different board. For ten
minutes the board played its test signal into its own capture pin while two
downloads at a time ran against its web page and an MQTT broker on the same
network took its messages:

| | Result |
| --- | --- |
| Patterns heard | 12,673 good, 0 bad, 0 missed |
| Frames decoded | 8,449 good, 0 bad |
| Gaps in capture | 0 |
| Sent over Wi-Fi | 111 MB in 499 requests, no errors |
| Frames received by the broker | as many as the board counted, in every 10-second report |
| Free memory at the lowest | 48 KB |

Also seen there:

- 300 settings saved to flash during capture, with no gap.
- The broker stopped for 11 seconds: the board counted the messages it could not
  send, and reconnected by itself.
- A download too slow for the test signal, which is far busier than a real bus,
  marked the loss in the trace.
- MQTT over TLS, with the same downloads running, to a public test broker for
  about a minute at a time: the board connected, every message that arrived was
  readable, and capture had no gap. It refused the same broker's other port,
  whose certificate comes from a private authority, and sent nothing there. Free
  memory went down to 10 KB in the first run. TLS buffers are now held only while
  they are used, and a 40-second run after that change stayed above 36 KB.
- When a broker is slow to confirm a status report, the board sends the report
  again each second, so it can arrive more than once. Frames are sent once.
- Wi-Fi dropped once in a 30-second trial of an earlier version, and came back
  by itself in about 9 seconds with no gap in capture. The cause is not known. It
  did not happen in the three ten-minute runs after it. The board now prints the
  reason when it does.

The portable half is tested by `cargo test`: the self-check signal, sampled as
the board would sample it, decodes without an error, lost samples are noticed,
and `cec-ctl` in the build VM read a trace it wrote (20 of 20 frames).

Not tested: MQTT over TLS for longer than about a minute, a XIAO itself, the
breadboard circuit, a real bus, and unplugging USB while it runs.
