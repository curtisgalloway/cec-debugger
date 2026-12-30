<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# cec-tap: a passive HDMI-CEC sniffer on a Pi Zero 2 W

Watch or record the CEC traffic between an HDMI source and a display. CEC is the
one-wire bus HDMI devices use to send each other remote control and power
commands. The tap is [designed to only listen](docs/how-it-works.md#staying-passive):
it claims no address and sends no messages.

```bash
sudo cec-tap watch                 # decode live, Ctrl-C to stop
sudo cec-tap record 60 trace.pin   # save 60 seconds of pin timing
cec-tap decode trace.pin           # decode it again, any time
sudo cec-tap doctor                # check the driver and CEC port
sudo cec-tap publish               # optional: send decoded frames to MQTT
```

- `record` never overwrites a file, and exits with status 1 if the bus was silent.
- `watch` and `decode` remove pulses under 100 µs, which are
  [ringing](docs/how-it-works.md#ringing), and hide timing warnings. `--raw`
  skips the filter; `--warnings` shows the warnings.
- `cec-tap --help` lists every exit status.

## 1. Build the image

On an Apple Silicon Mac with [Lima](https://lima-vm.io), or as root on arm64
Debian or Ubuntu with the packages listed in `lima/cec-tap.yaml`:

```bash
./build.py
```

About 90 seconds after the first run. The result is `out/cec-tap.img.xz` and its
manifest.

To let a coding agent log in to the Pi, see
[A login for a coding agent](docs/image.md#a-login-for-a-coding-agent-optional).

## 2. Flash a card

Open the manifest in Raspberry Pi Imager, not the `.img.xz`. Without the manifest
Imager skips its settings screens, and the card has no account to log in with.

```bash
open -a "Raspberry Pi Imager" --args --repo "$PWD/out/cec-tap.rpi-imager-manifest"
```

Choose Raspberry Pi Zero 2 W, then `cec-tap`, then the card. Set a username,
password and Wi-Fi, and turn SSH on.

## 3. Wire the tap

| Cat5e conductor | HDMI contact | Pi 40-pin header |
| --- | --- | --- |
| Blue | 13, CEC | Physical 31, BCM GPIO 6 |
| White/blue | 17, DDC/CEC ground | Physical 30, GND |

**Keep the Pi powered while the tap is connected.** An unpowered Pi can load the
CEC line and stop the TV and source from talking.

## 4. Check it

SSH in and run `sudo cec-tap doctor`, which names the step that failed. Then run
`sudo cec-tap watch` and press Volume or Input on the TV remote. The tap works
only when a decoded frame appears; silence proves nothing.

| Symptom | Check |
| --- | --- |
| Missing driver | `modinfo cec-gpio`. If not found, see [The driver](docs/image.md#the-driver). |
| Overlay not loaded | `dtoverlay=cec-tap` under `[pi02]` in `/boot/firmware/config.txt`, then reboot. |
| Wrong adapter | `cec-ctl --list-devices`. The tap is the one with driver `cec-gpio` and name `cec-tap`; its number can change. |
| GPIO conflict | `sudo dmesg \| grep -i -e cec -e gpio` and `sudo grep gpio-6 /sys/kernel/debug/gpio`. |
| Silent bus | Press Volume or Input on the TV remote while recording. Still silent: check that CEC is on in the TV's settings, then contacts 13 and 17. |

**Before rebooting into a newer kernel** from `apt upgrade`, check that it has the
driver: see [The driver](docs/image.md#the-driver).

## More

- [MQTT](docs/mqtt.md): publish decoded frames to a broker. Off until configured.
- [The image](docs/image.md): what it changes, how to roll back, and the driver.
- [How it works](docs/how-it-works.md): the ringing filter and staying passive.
- [The XIAO tap](docs/board.md): the same tap on a Wi-Fi module. In development.
- [Testing](docs/testing.md): what has been checked, and what has not.

## Development

```bash
python3 -m unittest discover -s tests
./build.py boot-test    # boot the image in an emulator, about 2 minutes
```

The stock Raspberry Pi OS image is pinned by checksum in `build.py` and is never
modified. `limactl stop cec-tap` frees the build VM's memory; `limactl delete
cec-tap` removes it.

## License

Apache 2.0, except `module/` and `tests/simbus/`, which are GPL-2.0 kernel code.
