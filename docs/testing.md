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
Rust decoder has not run on a microcontroller or against a live bus. With a
message too short for a field it leaves the field out, where `cec-ctl` prints
bytes left over from an earlier message, and it names only one CDC sub-message.

The [XIAO firmware](board.md) (2026-12-28) builds, and has not run on hardware. Its
portable half is tested by `cargo test`: the self-check signal, sampled as the
board would sample it, decodes without an error, lost samples are noticed, and
`cec-ctl` in the build VM read a trace it wrote (20 of 20 frames).

Not tested: `publish` on the Pi against a real broker, `watch` against the live bus, the tap wired inline instead of on a
spare port, and buses other than this one.
