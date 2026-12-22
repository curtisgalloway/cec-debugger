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

Not tested: `publish` on the Pi against a real broker, `watch` against the live bus, the tap wired inline instead of on a
spare port, and buses other than this one.
