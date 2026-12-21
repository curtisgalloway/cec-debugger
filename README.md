<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# cec-tap: a passive HDMI-CEC sniffer on a Pi Zero 2 W

Boot the card, SSH in, and run one command to watch the CEC traffic between an
HDMI source and a display, or save a timing trace to decode later.

```bash
sudo cec-tap watch                 # decode live, Ctrl-C to stop
sudo cec-tap record 60 trace.pin   # save 60 seconds of pin timing
cec-tap decode trace.pin           # decode it again, any time
sudo cec-tap doctor                # check the driver and adapter
```

`record` never overwrites a file. It exits with status 1 if the bus was silent.
`cec-tap --help` lists every exit status. On another Linux machine, decode a
trace with `cec-tap decode` or `cec-ctl --analyze-pin trace.pin` (package
`v4l-utils`); only `cec-tap` filters ringing.

**Ringing.** With the tap on a TV's spare HDMI port, the first real capture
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

**Terms.** *CEC*: the one-wire bus HDMI devices use to send each other remote
control and power commands. *Adapter*: a CEC port as Linux sees it,
`/dev/cecN`. *Logical address*: the number a device claims when it joins the
bus; the tap never claims one. *Overlay*: a small file that tells the Pi's
kernel about added hardware. *Pin monitoring*: recording each time the wire
goes high or low. *Imager*: Raspberry Pi Imager, the card-writing program.

## Wiring

| Cat5e conductor | HDMI contact | Pi 40-pin header |
| --- | --- | --- |
| Blue | 13, CEC | Physical 31, BCM GPIO 6 |
| White/blue | 17, DDC/CEC ground | Physical 30, GND |

Keep the Pi powered while the tap is connected. An unpowered Pi can load the
CEC line and stop the TV and source from talking.

## Flash a card

Open the manifest, not the `.img.xz`. Imager offers its settings screens
(hostname, login, Wi-Fi, SSH) for this image only through the manifest, and
without them the card has no account to log in with.

```bash
open -a "Raspberry Pi Imager" --args --repo "$PWD/out/cec-tap.rpi-imager-manifest"
```

Choose Raspberry Pi Zero 2 W, then `cec-tap`, then the card. Set a username,
password and Wi-Fi, and turn SSH on.

## First boot checklist

Run `sudo cec-tap doctor` first. It names the step that failed.

| Symptom | Check |
| --- | --- |
| Missing driver | `modinfo cec-gpio`. If not found, see [The driver](#the-driver). |
| Overlay not loaded | `dtoverlay=cec-tap` under `[pi02]` in `/boot/firmware/config.txt`, then reboot. |
| Wrong adapter | `cec-ctl --list-devices`. The tap is the one with driver `cec-gpio` and name `cec-tap`; its number can change. |
| GPIO conflict | `sudo dmesg \| grep -i -e cec -e gpio` and `sudo grep gpio-6 /sys/kernel/debug/gpio`. |
| Silent bus | Press Volume or Input on the TV remote while recording. Still silent: check that CEC is on in the TV's settings, then contacts 13 and 17. |

The tap works only when a decoded frame appears. Silence proves nothing.

## Build

```bash
./build.py              # about 90 seconds after the first run
./build.py boot-test    # boot the image in an emulator, about 2 minutes
python3 -m unittest discover -s tests
```

This needs an Apple Silicon Mac with [Lima](https://lima-vm.io), or arm64
Debian or Ubuntu as root with the packages listed in `lima/cec-tap.yaml`. The
stock Raspberry Pi OS image is pinned by checksum in `build.py` and is never
modified. The result is `out/cec-tap.img.xz` and its manifest.

`limactl stop cec-tap` frees the build VM's memory; `limactl delete cec-tap`
removes it.

## What changes in the image

| Path | What |
| --- | --- |
| `/boot/firmware/overlays/cec-tap.dtbo` | The overlay, from `files/cec-tap.dts` |
| `/boot/firmware/config.txt` | `dtoverlay=cec-tap`, Zero 2 W only |
| `/usr/lib/modules/KERNEL/updates/cec-gpio.ko` | The driver, plus the module index files |
| `/usr/local/bin/cec-tap` | The helper |
| `/etc/udev/rules.d/60-cec-tap.rules` | Only root may open the tap |

**Roll back** on a running Pi, then reboot:

```bash
sudo sed -i '/^# cec-tap: /,/^\[all\]$/d' /boot/firmware/config.txt
sudo rm -f /boot/firmware/overlays/cec-tap.dtbo /usr/local/bin/cec-tap /etc/udev/rules.d/60-cec-tap.rules /usr/lib/modules/*/updates/cec-gpio.ko
sudo depmod -a
```

Or flash the stock image.

## The driver

The packaged kernel (6.18.65) ships neither the `cec-gpio` driver nor the pin
monitoring code. Raspberry Pi turned both on in
[PR 7848](https://github.com/raspberrypi/linux/pull/7848), merged 2026-12-09,
after that kernel was packaged.

Until then `module/` builds the same upstream driver as an add-on for exactly
that kernel. The stock kernel and its other modules are untouched. The one
source change is where the driver keeps its per-adapter state; see
`git log module/`. It logs "loading out-of-tree module taints kernel", which is
expected.

After `apt upgrade` installs a newer kernel, the add-on no longer applies and
the tap needs that kernel's own driver. Before rebooting into it, look for a
new version in `ls /usr/lib/modules`, then run
`modinfo -k VERSION-rpi-v8 cec-gpio`. If that fails, keep the current kernel or
rebuild the image. `build.py` skips the add-on when the kernel has the driver.

## Staying passive

The hardware can transmit, so the design avoids every path that does:

- `cec-tap` uses only `cec-ctl --monitor-pin`. It sets no address and sends
  nothing, and refuses to run if the adapter has claimed an address.
- The GPIO is open drain: it can pull the wire low but never drives it high.
- One theoretical exception is in the upstream driver. If monitoring starts at
  the instant a frame begins, and that frame has a bit that is too short, the
  driver sends the standard CEC error pulse.

## What has been tested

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

Not tested: `watch` against the live bus, the tap wired inline instead of on a
spare port, and buses other than this one.

## License

Apache 2.0, except `module/` and `tests/simbus/`, which are GPL-2.0 kernel code.
