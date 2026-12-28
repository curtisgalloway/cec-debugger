<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# The XIAO tap: first check and breadboard

This is step 2 of the [board design](superpowers/specs/2026-12-24-cec-tap-board-design.md):
proving that a small Wi-Fi module can do what the Pi tap does. **It has not run on
real hardware yet.**

**Terms.** *XIAO*: Seeed's thumb-sized ESP32-C6 module with USB-C and Wi-Fi.
*ESP-IDF*: the chip maker's development kit, which the build downloads. *Edge*:
the CEC wire changing level. *Glitch*: a pulse under 100 µs, which is
[ringing](how-it-works.md#ringing), not data. *Broker*: an MQTT server.

| Program | Needs | Does |
| --- | --- | --- |
| `cec-tap-check` | the XIAO and USB | Plays a known signal on pin D10, captures it and grades itself |
| `cec-tap-board` | the breadboard circuit | Listens on pin D2; frames go to USB, a web page and MQTT |

## Build

Once, install the two helpers and nightly Rust:

```bash
cargo install espflash ldproxy
rustup toolchain install nightly --component rust-src
```

Then build. The first build downloads about 4 GB into `.embuild/`:

```bash
cd firmware/cec-tap-board
cargo build --release
```

## Check the module alone

**Leave every pin of the XIAO unconnected.** This program drives D10.

1. Plug the XIAO into USB and load the check. It starts by itself and prints a
   report every 10 seconds:

   ```bash
   cargo run --release --bin cec-tap-check
   ```

2. Type these with your own values, one at a time. They are kept on the board,
   never printed back. `mqtt-user` and `mqtt-password` are for a broker that
   needs them:

   ```
   set wifi-name NAME
   set wifi-password PASSWORD
   set mqtt-url mqtts://BROKER:8883
   restart
   ```

3. Load the Wi-Fi while it runs. Use the address the board prints:

   ```bash
   while curl -sf -o /dev/null http://ADDRESS/trace.pin; do :; done
   ```

It passes when, after ten minutes under that load, the report says all of these:

- `capture PASS`, which means every edge was heard within half a microsecond of
  where it was played, and every frame decoded
- `0 gaps`
- `Wi-Fi up (1 changes)`, and pages served still counting up
- `MQTT up`, `confirmed` rising by one with each report, and `dropped` no longer
  rising once MQTT is up
- bytes free `at worst` staying well above zero

Any gap at all needs explaining before going on, even one.

Not checked: whether the broker's certificate has expired. The chip has no clock
until the network tells it the time.

The signal is harder than a real bus: three glitches on each rising edge, down to
1.5 µs, and bursts of 250,000 edges a second.

## Breadboard

```
HDMI breakout                74LVC1G17 (SOT-23-5)           XIAO
 13 CEC ---+---[1 k]---------- 2 A      4 Y ------------- D2
           |                   3 GND    5 VCC ---+------- 3V3
        [2.2 M]                1 not connected   |
           |                                 [100 nF]
 17 GND ---+-------------------------------------+------- GND
```

- The buffer passes signals one way, so the XIAO cannot pull the bus low. Never
  connect CEC straight to the XIAO.
- Connect nothing else on the breakout, above all not 18 (+5 V) or 19.
- Keep the capacitor close to the buffer's pins 3 and 5.

Power the XIAO first, then plug the cable into a spare HDMI port on the TV. Load
the tap with `cargo run --release --bin cec-tap-board`. Frames appear as JSON
lines when you press Volume or Input on the TV remote. `bus LOW` in the report
means the cable is unplugged or something holds the bus down.

## Compare it with the Pi

Both taps go in spare ports of the same TV. Record both for the same ten minutes
of normal TV use, with the Wi-Fi load above running:

1. On the Pi: `sudo cec-tap record 600 pi.pin`
2. On the computer, with the board's USB port in place of `PORT`:
   `cat /dev/cu.PORT | tee board.log`
3. Copy `pi.pin` over, and turn it into frames where `cec-ctl` runs:
   `tests/reference.py expected pi.pin > pi.jsonl`
4. `tests/compare_taps.py board.log pi.jsonl`

It must print `PASS`: every complete frame the same in bytes, acknowledgment and
order. Then save a trace from the board's web page and read it on Linux with
`cec-tap decode`.

Keep these recordings out of the repository. They describe your devices.
