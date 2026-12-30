<!--
SPDX-FileCopyrightText: 2026 Curtis Galloway
SPDX-License-Identifier: Apache-2.0
-->

# What the image contains

**Terms.** *Overlay*: a small file that tells the Pi's kernel about added
hardware. *Pin monitoring*: recording each time the wire goes high or low.
*udev rules*: what Linux uses to set permissions on a device.

## What changes from stock Raspberry Pi OS

| Path | What |
| --- | --- |
| `/boot/firmware/overlays/cec-tap.dtbo` | The overlay, from `files/cec-tap.dts` |
| `/boot/firmware/config.txt` | `dtoverlay=cec-tap`, Zero 2 W only |
| `/usr/lib/modules/KERNEL/updates/cec-gpio.ko` | The driver, plus the module index files |
| `/usr/local/bin/cec-tap` | The helper |
| `python3-paho-mqtt` | Debian package, installed with `dpkg`, for the optional MQTT publisher |
| `/etc/systemd/system/cec-tap-mqtt.service` | The publisher, enabled, skipped until `/etc/cec-tap/mqtt.env` exists |
| `/etc/udev/rules.d/60-cec-tap.rules` | Only root may open the tap |

## A login for a coding agent (optional)

By default the image has no account; Raspberry Pi Imager adds yours. To let a
coding agent on your computer run checks on the Pi itself, build with its SSH
public key:

```bash
./build.py --agent-key ~/.ssh/AGENT_KEY.pub
```

This writes `out/cec-tap-agent.img.xz` and its manifest. The image gets an
account named `claude` with that key, no password, and `sudo` for everything.
Still turn SSH on in Raspberry Pi Imager.

**Never publish this image or give someone the card.** Whoever holds the private
key controls every Pi flashed from it. To remove the account from a running Pi:

```bash
sudo rm -f /etc/sudoers.d/010_claude
sudo userdel --remove claude
```

## Roll back

On a running Pi, then reboot:

```bash
sudo sed -i '/^# cec-tap: /,/^\[all\]$/d' /boot/firmware/config.txt
sudo systemctl disable --now cec-tap-mqtt
sudo rm -f /boot/firmware/overlays/cec-tap.dtbo /usr/local/bin/cec-tap /etc/udev/rules.d/60-cec-tap.rules /usr/lib/modules/*/updates/cec-gpio.ko /etc/systemd/system/cec-tap-mqtt.service
sudo rm -rf /etc/cec-tap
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
