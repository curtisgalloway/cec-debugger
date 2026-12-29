<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# CEC Tap board: design

Status: approved by Curtis on 2026-12-26.

**Terms.** *CEC*: the one-wire bus HDMI devices use to send each other remote
control and power commands. *XIAO*: Seeed Studio's thumb-sized microcontroller
modules; the *XIAO ESP32-C6* is one with Wi-Fi. *Edge*: one change of the CEC
wire between high and low. *Ringing*: short false pulses as the wire changes
level. *Frame*: one CEC message. *`.pin` trace*: the text file of edge times
that `cec-ctl --store-pin` writes. *`cec-ctl`*: the Linux CEC tool the Pi tap
uses to decode. *MQTT*: a small publish/subscribe messaging protocol. *ESP-IDF*:
Espressif's framework for its chips.

Items marked **(call)** are the author's choices, not something Curtis asked for.

## Intent

A small manufactured board that does what the Pi Zero 2 W tap does, for Curtis
and some friends. Plug it into a spare HDMI port on a TV, power it over USB-C,
and see decoded CEC traffic in a browser. No SD card, image build or SSH.

## Goals

- A friend can plug it in and join it to Wi-Fi from a phone, with no developer
  tools.
- A web page served by the board shows decoded frames live and saves `.pin`
  traces.
- The same decoded frames go out over USB, and optionally over MQTT in the
  Pi tap's message format ([mqtt.md](../../mqtt.md)).
- Listen-only by circuit, not only by firmware.
- An unpowered board does not disturb the bus.

## Non-goals

- Sending CEC commands, claiming an address, or acknowledging frames.
- HDMI pass-through, video, or reading display information (EDID).
- Replacing the Pi tap, which stays supported.
- Selling the board. Licensing and radio certification need a new look first.
- Over-the-air updates in version 1 **(call)**. Leave room in the flash layout to
  add them later.

## Anti-goals

- A board that ever makes someone's TV misbehave.
- "HDMI" in the product name, or its logo on the board, case or web page. Plain
  wording such as "plugs into an HDMI port" is fine in instructions.

## Approaches considered

| | Trade-off |
| --- | --- |
| A. ESPHome's CEC component | Least work. Messages only: no pulse timing or traces, and unknown behavior with ringing. |
| **B. Our own firmware (picked)** | Matches the Pi tap, including the filter and traces. A real software project to write and maintain. |

Curtis picked B on 2026-12-24, in **Rust** on ESP-IDF, **listen-only**. The
board is the same for either, so A stays available as a fallback.

Pass-through was dropped: it puts high-speed video on the board and risks the
picture, while a spare port already sees the bus.

## Hardware

```
TV spare port ==cable== [HDMI-A socket]
                          13 CEC --+--[series R]--[Schmitt buffer]--> XIAO input
                                   |
                              [ESD part to GND]   [large R to GND]
                          17 + shell --- GND
USB-C power --> XIAO --> 3V3 --> buffer
```

- **Module:** XIAO ESP32-C6, soldered by its edge pads. Its own USB-C port is
  the only power input. The antenna end sits at the board edge with no copper
  under or beside it.
- **Connector:** one full-size HDMI-A socket, surface mount. Only contact 13
  (CEC), contact 17 (ground) and the shell are used. Leave every other contact
  unconnected, including 18 (+5 V) and 19 (hot plug).
- **Buffer:** 74LVC1G17 or equivalent, powered from the XIAO's 3.3 V. It is a
  one-way Schmitt-trigger part with power-off isolation, so firmware cannot pull
  the bus low and an unpowered board does not feed the bus into its supply.
- **Protection:** an ESD part from CEC to ground only. Nothing may clamp CEC to
  the board's 3.3 V rail, which would load the bus when unpowered.
- **Defined level when unplugged (call):** a pull-down of about 2.2 MΩ. The bus
  pull-up is about 27 kΩ, so the effect is small, and an unplugged cable reads
  as constantly low, which the web page can report.
- **Unpowered load:** at most 1.8 µA from CEC at 3.3 V, measured on every board
  **(call)**. That is the commonly quoted CEC limit; confirm it before the
  schematic. The 2.2 MΩ pull-down alone takes 1.5 µA, so expect to raise it or
  drop it. Buffer datasheets guarantee only about 10 µA at worst, although
  typical parts leak far less, so measurement decides, not the worst-case sum.
- **Status LED (call):** one, near the edge: waiting for Wi-Fi, running, or
  seeing traffic. Pattern, not color, carries the meaning. Mark its polarity on
  the silkscreen with a bar and a diode symbol.
- **Test points (call):** CEC, buffer output, 3.3 V, ground.
- **Board:** two layers, small parts on one side, revision letter on the
  silkscreen. JLCPCB places the small parts; Curtis solders the XIAOs.
- **Quantity (call):** five for revision A.
- **Case:** small 3D-printed two-part case with openings for HDMI and USB-C, a
  view of the LED, a pinhole over the XIAO's BOOT button, and no metal near the
  antenna.

## Firmware

Rust crates in `firmware/` in this repository. `cec-tap-board` builds on its own,
because it needs nightly Rust and the chip's target; the others share a workspace:

| Crate | Job | Runs on |
| --- | --- | --- |
| `cec-decode` | Edges in; filtered edges, frames, JSON and `.pin` text out. No hardware access, no clock of its own. | Board and Mac |
| `cec-decode-cli` | Decodes a saved `.pin` file to the same JSON. For testing and use without Linux. | Mac, Linux |
| `cec-tap-core` | Samples to edges, the edge history, the self-check signal and its judge, USB commands. No hardware access. | Board and Mac |
| `cec-tap-board` | Capture, Wi-Fi, web page, USB, MQTT, settings. | XIAO |

### Capture

- Each edge gets a microsecond-or-better hardware timestamp. Wi-Fi activity must
  not shift timestamps or lose edges.
- A real 30-second capture from the TV had 8,957 pulses, 3,171 of them under
  100 µs, the shortest 1.4 µs, with up to 1,195 edges in a second and 10 in a
  millisecond. Capture must sustain at least 5,000 edges a second.
- If edges are ever lost, count them and say so on the page, over USB and in the
  trace. Never drop silently.
- The parallel input peripheral (PARLIO) samples the pin every 0.5 µs and DMA
  writes the samples to memory, so no edge waits for the processor. Lost samples
  show up as a count that falls behind the clock. To be confirmed on hardware
  in step 2.

### Filter and decoder

- Same rule as `Deglitcher` in `files/cec-tap`: remove every pulse under 100 µs.
- Same live behavior: decode a frame as soon as the bus goes quiet.
- Frames carry the fields listed in [mqtt.md](../../mqtt.md), with the same names and
  JSON formatting, including `POLL` and `complete: false`.
- Every opcode in the CEC specification that `cec-ctl` names gets the same name.
- `fields` matches `cec-ctl` for the opcodes that appear in the test traces.
  Other opcodes publish an empty `fields`; the raw bytes are always there
  **(call)**.
- Write the decoder from its observed output and public descriptions. Do not
  copy `cec-ctl` or kernel source, so it can stay Apache 2.0.

### Web page

```
CEC Tap                                    live | 38 frames | 0 edges lost
[Pause] [Clear] [Save last capture] [Start recording]
19:41:07.592  Audio System -> All   REPORT_PHYSICAL_ADDR  2.0.0.0   ack
19:41:07.655  TV -> Playback 1      GIVE_POWER_STATUS               ack
```

- Works on a phone and needs no internet access or outside files.
- *Save last capture* downloads the most recent raw edges the board holds: at
  least 16,000, which is about 14 seconds of a constantly busy bus or 50 seconds
  of the mixed traffic in the reference capture. Hold more if memory allows.
- *Start recording* streams raw edges to the browser until stopped, so length is
  not limited by the board's memory.
- Traces are unfiltered, and `cec-tap decode` on Linux must read them. They need
  `cec-ctl`'s end-of-bit markers (a repeated `0x1` after a frame's last bit) as
  well as edges, because `decode` does not add them. Test a board-made trace on
  Linux as soon as capture works.
- Shows clearly when the bus is silent or held low, and that silence does not
  prove the tap works.
- Read-only, with no login **(call)**. Anyone on the same network can view it.
  It shows CEC traffic only, never a password.

### Setup and settings

- With no Wi-Fi saved, or after holding BOOT for five seconds while running, the
  board starts its own password-protected Wi-Fi network with a setup page.
- That password is random per board, made on first start and printed over USB,
  so Curtis can label each board **(call)**.
- The setup page holds the Wi-Fi name and password, an optional board name, and
  optional MQTT settings with the Pi tap's keys and defaults. Settings can be
  changed only in setup mode, which needs a hand on the board **(call)**.
- Setup mode ends after ten minutes if Wi-Fi was already saved.
- The board is reachable by name on the local network as `cec-tap-XXXX.local`,
  where `XXXX` is unique to it, and prints its address over USB.
- Capture and USB output work with no Wi-Fi at all.

### USB and MQTT

- USB appears as a serial port. Frames are one JSON object per line; status
  lines start with `#`.
- MQTT matches [mqtt.md](../../mqtt.md): frames, retained `online`/`offline` status,
  TLS on by default with certificate checks, and a count of dropped frames after
  an outage. It is off until configured. The default topic adds the board's
  `XXXX` suffix so two boards on one broker do not collide **(call)**.
- Frame times come from network time. Before the first sync, `time` is `null`
  rather than wrong **(call)**.

- Certificate checks use the public authorities bundled in the firmware. A broker
  with a private or self-signed certificate needs TLS turned off **(call)**.

### Updates

- A friend updates from a web page in desktop Chrome or Edge: plug the board in
  over USB and click. The page is on this repository's GitHub Pages site and
  serves the released firmware **(call)**.
- An update keeps the saved settings and the setup password.

## Order of work and checks

Each step must pass before the next one starts.

1. **Decoder on the Mac.** Decodes `tests/data/simulated.pin` and the real
   30-second capture to the same frames as `cec-tap` with `cec-ctl`
   (expected: 81 frames from the real one, 38 of them messages with fields).
   `cec-tap decode` prints text, so the expected JSON comes from a small test
   harness: `Deglitcher`, then `cec-ctl --analyze-pin`, then `FrameParser`, run in
   the build VM. Compare everything except `time`.
   The real capture stays in the ignored `cache/` folder and is never committed,
   nor is anything decoded from it: this repository is public (Curtis,
   2026-12-26). Tests that need it skip with a message when it is absent.
2. **Breadboard.** A XIAO ESP32-C6, an HDMI breakout and the chosen buffer, next
   to the Pi tap on the same bus. Capture is proven first, under Wi-Fi load.
   Over ten minutes of normal TV use, every complete frame matches in bytes,
   acknowledgment and order. Frames that broke off are counted and explained, not
   a failure **(call)**.
3. **Unpowered test.** With the breadboard's USB unplugged and its cable still
   connected, the Pi tap still sees normal traffic and the TV remote still
   controls the source. The unpowered leakage is measured against the limit.
4. **Firmware features.** Setup, page, traces, USB and MQTT on the breadboard. A
   friend completes Wi-Fi setup from written instructions alone.
5. **Board.** Schematic, layout and review by the usual block-by-block process,
   with Curtis reviewing each block. Pre-order checklist, then Curtis orders.
6. **Revision A.** Steps 2 and 3 repeated on the finished board, in its case,
   behind a real TV.

## Known risks

- **Rust on ESP-IDF is community-maintained.** Espressif's paid Rust support goes
  to `esp-hal`, a different library without ESP-IDF underneath. Step 2 starts
  with a check that capture, Wi-Fi, the web server and MQTT over TLS all work on
  the C6. If they do not, bring `esp-hal` or C++ back to Curtis as a decision.
- **Other TVs differ.** Only one bus has been measured. Friends' TVs may ring
  more, or have spare ports that see less traffic.
- **Wi-Fi behind a TV** can be weak. The XIAO has a connector for an external
  antenna if the built-in one is not enough.

## Left to the builder

Pin choice, exact part numbers and values within the limits above, capture
peripheral, internal buffering, web page styling, crate versions, board outline
and case shape.
