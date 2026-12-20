# Make my Raspberry Pi Zero 2 W image a passive HDMI-CEC sniffer

Implement and test this in the existing image project. I want to boot the Zero 2 W, SSH in, and run one command to watch CEC traffic between an existing HDMI source and display. I also want to save a short timing trace and decode it later. Make the change reproducible and give me the resulting image or patch and exact usage commands.

## Fixed hardware

I'm tapping a full-size HDMI Type A pass-through in parallel. The Pi has separate USB power. Its mini-HDMI port is unrelated to the tap.

| Cat5e conductor | HDMI contact | Pi 40-pin header |
| --- | --- | --- |
| Blue | 13, CEC | Physical 31, BCM GPIO 6 |
| White/blue | 17, DDC/CEC ground | Physical 30, GND |

Only these two wires are connected. Omit HPD and +5 V sense entirely. Leave GPIO 27 and GPIO 25 free. Preserve the existing HDMI/KMS setup, remote access, networking and unrelated image settings.

## Locate the target and make the change

1. Inspect the workspace and project instructions. Identify the Zero 2 W build profile, OS, boot partition, kernel and module tree. Prefer changing the image recipe. If given only a disk image, work on a copy and provide a repeatable patch procedure. If the target is ambiguous, ask for its path before writing. Do not flash media, reboot another machine or modify the build host's boot files.
2. Check the **target** for `CONFIG_CEC_GPIO=y` or `=m` and the CEC pin framework. For a module, confirm the matching `cec-gpio.ko*` is shipped and can autoload. If missing, use the project's kernel/package mechanism to include it. An overlay alone cannot add a missing driver. Include `cec-ctl` (Debian/Raspberry Pi OS package `v4l-utils`) and provide `dtc` in the build environment. Check for GPIO 6 conflicts, including early boot settings.
3. Add one standalone Linux `cec-gpio` adapter. Use an equivalent existing overlay if verified, or keep this source as `cec-tap.dts`. The first 6 selects BCM GPIO 6. The second is the GPIO flags cell, active high plus open drain (0x2 | 0x4). Never drive the bus push-pull high.

```dts
/dts-v1/;
/plugin/;

/ {
    compatible = "brcm,bcm2835";

    fragment@0 {
        target-path = "/";
        __overlay__ {
            cec-tap {
                compatible = "cec-gpio";
                /* BCM GPIO 6, flags 6 = active high + open drain */
                cec-gpios = <&gpio 6 6>;
                status = "okay";
            };
        };
    };
};
```

4. Compile with `dtc -@ -I dts -O dtb -o cec-tap.dtbo cec-tap.dts`. Install in the firmware's overlays directory and enable `dtoverlay=cec-tap` exactly once in the effective boot configuration. On recent Pi OS this is usually `/boot/firmware/config.txt`, on older images `/boot/config.txt`. Respect includes, conditional sections and custom paths. For shared images, scope the change to the intended profile. Reapplying the patch must be harmless.

## Capture behavior

Provide a small on-demand helper, for example `sudo cec-tap watch` and `sudo cec-tap record 60 trace.pin`. No continuous logging or new network service.

- Enumerate adapters. Match the device to the new platform node or driver via sysfs and verify pin monitoring capability. Never rely on device number or pick the first adapter. Fail with diagnostics on missing or ambiguous matches. Check that the adapter remains unconfigured, with no claimed logical addresses.
- Keep the tap passive. Do not assign addresses, register a device role, poll the bus, request topology, transmit test messages, inject errors or start a CEC client that claims the adapter. Leave GPIO ownership with the kernel driver. The hardware is transmit-capable, so avoid granting broad device access.
- Verify syntax with the installed utilities. For a resolved device path in `$dev`, the intended operations are below. Use a fresh capture path and avoid overwriting files. Keep offline decoding usable without the Pi connected.

```sh
cec-ctl --list-devices
sudo cec-ctl -d "$dev" --monitor-pin
sudo cec-ctl -d "$dev" --monitor-pin --monitor-time 60 --store-pin trace.pin
cec-ctl --analyze-pin trace.pin
```

## Prove it works

- Build the image if possible. Inspect the generated boot and root filesystems. Apply the overlay offline with `fdtoverlay` to the target Zero 2 W DTB and verify that the new node resolves to the GPIO controller with cells 6 and 6. Test adapter selection with the native HDMI adapter first, with device numbers swapped and with the tap absent.
- On available authorized hardware, verify driver binding and pin monitoring. Use existing source or TV remote activity to generate known CEC traffic. Show a decoded frame and confirm offline replay of the saved trace. A quiet bus alone does not establish success.
- Return changed paths, build and rollback steps, artifact location, exact capture commands and actual test results. Separate offline checks from live verification. If hardware is unavailable, give me a short first-boot checklist covering missing driver, wrong adapter, GPIO conflict and silent bus.

## References

- [Linux CEC debugger wiring and pin monitoring](https://docs.kernel.org/admin-guide/media/cec.html#making-a-cec-debugger)
- [Raspberry Pi kernel GPIO CEC driver](https://github.com/raspberrypi/linux/blob/rpi-6.18.y/drivers/media/cec/platform/cec-gpio/cec-gpio.c)
- [Raspberry Pi firmware configuration](https://www.raspberrypi.com/documentation/computers/config_txt.html)
- [cec-ctl manual](https://manpages.debian.org/trixie/v4l-utils/cec-ctl.1.en.html)
