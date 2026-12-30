# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Boots the built image in QEMU and captures simulated CEC traffic with it.

Run with ./build.py boot-test. QEMU's Pi 3B has the same chip as the Zero 2 W,
so the image's own kernel, modules, udev, cec-ctl and cec-tap all run. QEMU
cannot feed signals into the Pi's GPIO pins, so there are two boots:

  pin    the shipped overlay as is: does the driver attach to GPIO 6?
  bus    the tap moved to a software GPIO chip (tests/simbus), which plays CEC
         frames: does a frame come out decoded, live and from a saved trace?

This does not test the wiring, GPIO 6 as an input, or a real bus.
"""

import concurrent.futures
from pathlib import Path
import re
import shutil
import subprocess
import time

import build

END = "CEC-TAP-TEST-DONE"
BOOT_SECONDS = 150

GUEST = r"""#!/bin/bash
exec > /root/result.txt 2>&1
export PATH=/usr/local/bin:$PATH
udevadm settle
echo "kernel $(uname -r)"
ls -l /sys/bus/cec/devices/ /dev/cec*
lsmod | grep -i cec
dmesg | grep -i -e cec -e simbus
echo "--- doctor"; cec-tap doctor; echo "doctor exit $?"
echo "--- mqtt"; echo "mqtt unit $(systemctl is-enabled cec-tap-mqtt)"
python3 -I -c "import paho.mqtt.client"; echo "paho exit $?"
cec-tap publish; echo "publish exit $?"
echo "--- char devices"; grep -w cec /proc/devices
echo "--- as user"; setpriv --reuid=1000 --regid=1000 --groups=44 \
    head -c0 /dev/$(basename /sys/devices/platform/cec-tap/cec*); echo "open exit $?"
echo "--- agent"
if id claude; then runuser -u claude -- sudo -n cec-tap doctor; echo "agent exit $?"; fi
grep "pin 6 " /sys/kernel/debug/pinctrl/*gpio*/pinmux-pins
grep "pin 6 " /sys/kernel/debug/pinctrl/*gpio*/pins
grep -i cec /sys/kernel/debug/gpio
S=/sys/kernel/debug/simbus
if [ -d $S ]; then
    cd /root
    echo "--- record"
    # Playback 1 broadcasts Active Source 1.0.0.0; then the TV sends User
    # Control Pressed (Volume Up) to Playback 1, which acknowledges it.
    # Send only once cec-ctl reports the bus level, i.e. once it is monitoring:
    # a fixed delay raced the helper's startup under emulation.
    (for i in $(seq 200); do grep -q "Initial Event: CEC Pin" record.out 2>/dev/null && break; sleep 0.1; done
     sleep 1; echo 4f821000 > $S/send; sleep 1; echo 044441 > $S/send) &
    cec-tap record 12 trace.pin > record.out 2>&1; echo "record exit $?"
    wait
    cat record.out
    echo "--- overwrite"; cec-tap record 1 trace.pin; echo "overwrite exit $?"
    echo "--- decode"; cec-tap decode trace.pin; echo "decode exit $?"
    echo "--- silent"; cec-tap record 3 silent.pin; echo "silent exit $?"
    echo "--- after"; cec-ctl -d /dev/$(basename /sys/devices/platform/cec-tap/cec*) \
        | grep -i -e "address" -e "mask"
    echo "driven low $(cat $S/driven_low) times"
    echo "--- unbind"; echo cec-tap > /sys/bus/platform/drivers/cec-gpio/unbind
    cec-tap doctor; echo "unbound exit $?"
    modprobe -r cec-gpio; echo "unload exit $?"
    dmesg | grep -e "Call trace" -e "WARNING:" -e "BUG:" -e "Oops"
fi
echo "--- done"
sync
mount -o remount,ro / || echo s > /proc/sysrq-trigger
sleep 1
echo CEC-TAP-TEST-DONE > /dev/console
"""

UNIT = """[Unit]
After=systemd-udev-settle.service local-fs.target
Wants=systemd-udev-settle.service
[Service]
Type=oneshot
ExecStart=/root/guest.sh
[Install]
WantedBy=multi-user.target
"""

# Same node as the shipped overlay, but on a software GPIO chip, plus a second
# cec-gpio adapter that cec-tap must ignore.
BUS_OVERLAY = """/dts-v1/;
/plugin/;
&{/} {
    mock: gpio-mock {
        compatible = "test,simbus";
        gpio-controller;
        #gpio-cells = <2>;
    };
    decoy-cec {
        compatible = "cec-gpio";
        cec-gpios = <&mock 9 6>;
    };
    cec-tap {
        compatible = "cec-gpio";
        cec-gpios = <&mock 6 6>;
        status = "okay";
    };
};
"""


def boot(name: str, raw: Path, work: Path) -> str:
    """Boots a copy of the image; returns what the guest script printed."""
    folder = work / name
    folder.mkdir()
    disk = folder / "sd.img"
    build.run("cp", "--sparse=always", raw, disk)
    with build.mounted(disk, folder / "root") as root:
        firmware = root / "boot/firmware"
        shutil.copy(firmware / "kernel8.img", folder)
        if name == "pin":
            build.run(
                "fdtoverlay", "-i", firmware / build.DTB, "-o", folder / "dtb",
                firmware / "overlays/cec-tap.dtbo",
            )  # fmt: skip
        else:
            (folder / "bus.dts").write_text(BUS_OVERLAY)
            build.run(
                "dtc", "-q", "-@", "-O", "dtb", "-o", folder / "bus.dtbo",
                folder / "bus.dts",
            )  # fmt: skip
            build.run(
                "fdtoverlay", "-i", firmware / build.DTB, "-o", folder / "dtb",
                folder / "bus.dtbo",
            )  # fmt: skip
            kernel = build.kernel_version(root)
            updates = root / "usr/lib/modules" / kernel / "updates"
            shutil.copy(work / "simbus.ko", updates)
            build.run("depmod", "--basedir", root / "usr", kernel)
        guest = root / "root/guest.sh"
        guest.write_text(GUEST)
        guest.chmod(0o755)
        (root / "etc/cloud/cloud-init.disabled").touch()
        units = root / "etc/systemd/system"
        (units / "guest.service").write_text(UNIT)
        (units / "guest.target").write_text(
            "[Unit]\nRequires=sysinit.target guest.service\nAllowIsolate=yes\n"
        )
    build.run("truncate", "--size=4G", disk)
    # With the Zero 2 W's device tree the emulated serial port is ttyAMA1.
    command = ["qemu-system-aarch64", "-M", "raspi3b", "-nographic"]
    # Time advances with instructions executed, not with the host's clock.
    # Otherwise host scheduling adds up to 0.5 ms of jitter to 0.6 ms pulses.
    command += ["-icount", "shift=2,sleep=off"]
    command += ["-kernel", str(folder / "kernel8.img")]
    # No initramfs: it takes 20 s to unpack and holds nothing the tap needs.
    command += ["-dtb", str(folder / "dtb")]
    command += ["-drive", f"file={disk},format=raw,if=sd", "-no-reboot"]
    command += ["-monitor", "none", "-serial", f"file:{folder}/serial0.log"]
    command += ["-serial", f"file:{folder}/serial1.log"]
    command += [
        "-append",
        "console=ttyAMA1,115200 panic=1 root=/dev/mmcblk0p2 rw "
        "rootwait systemd.unit=guest.target "
        # QEMU resets the machine on any watchdog write.
        "initcall_blacklist=bcm2835_wdt_driver_init",
    ]
    serial = folder / "serial0.log"
    deadline = time.monotonic() + BOOT_SECONDS
    with subprocess.Popen(command, stdin=subprocess.DEVNULL) as emulator:
        while emulator.poll() is None and time.monotonic() < deadline:
            time.sleep(1)
            if serial.exists() and END in serial.read_text(errors="replace"):
                break
        else:
            build.log(f"{name}: did not finish; reading what it left")
        emulator.terminate()
    with build.mounted(disk, folder / "root") as root:
        result = root / "root/result.txt"
        text = result.read_text(errors="replace") if result.exists() else ""
        for trace in (root / "root").glob("*.pin"):
            shutil.copy(trace, folder)
    if not text:
        for serial in sorted(folder.glob("serial*.log")):
            text += f"{serial}:\n{serial.read_text(errors='replace')[-3000:]}\n"
    return text


def main() -> None:
    raw = build.WORK / "cec-tap.img"
    if not raw.exists():
        raise SystemExit("build the image first: ./build.py")
    work = build.WORK / "boot-test"
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir()
    with build.mounted(raw, build.WORK / "root", read_only=True) as root:
        simbus = build.build_module(
            root, build.kernel_version(root), build.REPO / "tests/simbus", "simbus"
        )
        shutil.copy(simbus, work / "simbus.ko")
    build.log("booting the image twice in an emulator (a minute or two)")
    with concurrent.futures.ThreadPoolExecutor() as pool:
        pin_job = pool.submit(boot, "pin", raw, work)
        bus_job = pool.submit(boot, "bus", raw, work)
        pin, bus = pin_job.result(), bus_job.result()
    print(f"===== pin\n{pin}\n===== bus\n{bus}")

    build.check("--- done" in pin and "--- done" in bus, "both boots finished")
    build.check("doctor exit 0" in pin, "pin: driver autoloads and attaches to GPIO 6")
    build.check("mqtt unit enabled" in pin, "pin: the MQTT service is enabled")
    build.check("paho exit 0" in pin, "pin: paho-mqtt imports")
    build.check("publish exit 3" in pin, "pin: publish without a config file exits 3")
    build.check(
        re.search(r"^\s*\d+ cec$", pin, re.MULTILINE) is not None,
        "pin: /proc/devices has the char group cec that the service allows",
    )
    build.check("open exit 1" in pin, "pin: the video group cannot open the tap")
    if "(claude)" in pin:
        build.check("agent exit 0" in pin, "pin: the agent can run cec-tap with sudo")
    build.check("ignoring /dev/cec" in bus, "bus: the decoy adapter is ignored")
    decoded = bus.split("--- decode")[1].split("--- silent")[0]
    live = bus.split("--- record")[1].split("--- overwrite")[0]
    for where, text in (("live", live), ("saved trace", decoded)):
        for expected in ("ACTIVE_SOURCE", "phys-addr: 1.0.0.0"):
            build.check(expected in text, f"bus: {where} shows {expected}")
        build.check(
            "USER_CONTROL_PRESSED" in text and "volume-up" in text.lower(),
            f"bus: {where} shows the Volume Up key press",
        )
    build.check("record exit 0" in bus, "bus: record succeeds with traffic")
    build.check("overwrite exit 2" in bus, "bus: record refuses to overwrite")
    build.check("silent exit 1" in bus, "bus: a silent bus is not a success")
    build.check("Logical Address Mask       : 0x0000" in bus, "bus: no address claimed")
    build.check("driven low 0 times" in bus, "bus: the tap never drove the bus")
    build.check("function gpio_in" in pin, "pin: GPIO 6 is an input, not an output")
    build.check("unbound exit 3" in bus, "bus: a missing adapter is diagnosed")
    build.check("unload exit 0" in bus, "bus: the driver unloads")
    build.check("Call trace" not in bus + pin, "no kernel warnings")
    out = build.REPO / "tests/data"
    out.mkdir(exist_ok=True)
    shutil.copy(work / "bus/trace.pin", out / "simulated.pin")
