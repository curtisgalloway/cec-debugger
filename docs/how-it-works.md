<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# Ringing and staying passive

**Terms.** *Ringing*: short false pulses on the wire as it changes level.
*Adapter*: a CEC port as Linux sees it, `/dev/cecN`. *Open drain*: an output
that can pull a wire low but never drive it high.

## Ringing

With the tap on a TV's spare HDMI port, the first real capture
showed pulses of 3 to 55 µs on almost every rising edge once the TV and its
devices were active: the released wire rises slowly and crosses the Pi's input
threshold several times. Raw, `cec-ctl` turned them into thousands of "too
short" warnings and garbage frames. `decode` removes every pulse under 100 µs
first (the shortest real CEC pulse is a 0.4 ms low); on that trace it recovered
38 clean messages and no unknown frames. `watch` filters the same way live: it
runs `cec-ctl --store-pin -` into the filter and the filter into
`cec-ctl --analyze-pin -`, so messages appear as they happen. Both commands
also hide `cec-ctl`'s timing warnings and print how many they hid. `--raw`
skips the filter and `--warnings` shows the warnings.

On another Linux machine, decode a trace with `cec-tap decode` or
`cec-ctl --analyze-pin trace.pin` (package `v4l-utils`). Only `cec-tap` filters
ringing.

## Staying passive

The hardware can transmit, so the design avoids every path that does:

- `cec-tap` uses only `cec-ctl --monitor-pin`. It sets no address and sends
  nothing, and refuses to run if the adapter has claimed an address.
- The GPIO is open drain: it can pull the wire low but never drives it high.
- `cec-tap publish` only connects out to the broker. It opens no listening port,
  transmits nothing on CEC, logs no traffic, and the service is idle without
  its config file. Its unit gives it no capabilities, a read-only filesystem and
  access to the CEC devices and the network only.
- One theoretical exception is in the upstream driver. If monitoring starts at
  the instant a frame begins, and that frame has a bit that is too short, the
  driver sends the standard CEC error pulse.
