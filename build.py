#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Build the Pi Zero 2 W CEC tap image from stock Raspberry Pi OS Lite.

  ./build.py              download the stock image if needed, build into out/
  ./build.py boot-test    boot the built image in an emulator and decode
                          simulated CEC traffic with it

With --agent-key FILE the image also gets an account that a coding agent logs
in to with that SSH key, with sudo and no password. Never publish that image.

On a Mac both run in a Lima VM (lima/cec-tap.yaml), created on first use. On
arm64 Debian or Ubuntu, run them as root. The stock image is never modified.
"""

import argparse
import contextlib
import datetime
import hashlib
import json
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request

REPO = Path(__file__).resolve().parent
VM = "cec-tap"
WORK = Path("/var/tmp/cec-tap-build")  # on the VM's own disk

# To move to a newer release, copy these from the "Raspberry Pi OS Lite
# (64-bit)" entry of downloads.raspberrypi.com/os_list_imagingutility_v4.json
# (its .sha256 file, next to the image, has XZ_SHA256), then run both commands.
RELEASE = "2026-12-18"
STOCK_NAME = f"{RELEASE}-raspios-trixie-arm64-lite.img.xz"
STOCK_URL = (
    "https://downloads.raspberrypi.com/raspios_lite_arm64/images/"
    f"raspios_lite_arm64-{RELEASE}/{STOCK_NAME}"
)
XZ_SHA256 = "f825dceb1d0e3429b920a51cd21fb41a20d806e1f4c13290830c320729cc9ccf"
INIT_FORMAT = "cloudinit-rpi"

MQTT_PACKAGE = "python3-paho-mqtt"  # for the optional cec-tap publish
MQTT_UNIT = "cec-tap-mqtt.service"
KERNEL_FLAVOR = "+rpt-rpi-v8"  # the kernel a Zero 2 W boots
DTB = "bcm2710-rpi-zero-2-w.dtb"
AGENT = "claude"  # the account --agent-key adds
AGENT_SUDOERS = f"{AGENT} ALL=(ALL) NOPASSWD:ALL\n"
CONFIG_BLOCK = """\
# cec-tap: passive HDMI-CEC tap on GPIO 6, Zero 2 W only
[pi02]
dtoverlay=cec-tap
[all]
"""


def log(message: str) -> None:
    print(f"==> {message}", file=sys.stderr, flush=True)


def run(*command, **kwargs) -> subprocess.CompletedProcess:
    return subprocess.run([str(c) for c in command], check=True, **kwargs)


def output(*command) -> str:
    return run(*command, stdout=subprocess.PIPE, text=True).stdout.strip()


def sha256(path: Path) -> str:
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def check(condition: bool, message: str) -> None:
    if not condition:
        raise SystemExit(f"FAILED: {message}")
    log(f"ok: {message}")


# --- Mounting ---------------------------------------------------------------


@contextlib.contextmanager
def mounted(image: Path, target: Path, read_only: bool = False):
    """Mounts a Raspberry Pi OS image's two partitions at target."""
    flags = ["--read-only"] if read_only else []
    loop = output("losetup", "--show", "--find", "--partscan", *flags, image)
    options = "ro" if read_only else "rw"
    target.mkdir(parents=True, exist_ok=True)
    try:
        run("udevadm", "settle")
        run("mount", "-o", options, f"{loop}p2", target)
        run("mount", "-o", options, f"{loop}p1", target / "boot/firmware")
        yield target
    finally:
        subprocess.run(["umount", "--recursive", str(target)], check=False)
        run("losetup", "--detach", loop)


@contextlib.contextmanager
def scratch_chroot(lower: Path):
    """A throwaway writable copy of the image to install build tools in."""
    # A plain directory on the VM disk: overlayfs cannot use /tmp's tmpfs well.
    base = Path(tempfile.mkdtemp(prefix="chroot-", dir=WORK))
    root = base / "root"
    for name in ("upper", "work", "root"):
        (base / name).mkdir()
    try:
        run(
            "mount", "-t", "overlay", "overlay", "-o",
            f"lowerdir={lower},upperdir={base}/upper,workdir={base}/work", root,
        )  # fmt: skip
        for name in ("proc", "sys", "dev"):
            run("mount", "--bind", f"/{name}", root / name)
        resolv = root / "etc/resolv.conf"
        resolv.unlink(missing_ok=True)
        resolv.write_text(Path("/etc/resolv.conf").read_text())
        yield root
    finally:
        subprocess.run(["umount", "--recursive", str(root)], check=False)
        shutil.rmtree(base)


# --- The driver -------------------------------------------------------------


def kernel_version(root: Path) -> str:
    found = [p.name for p in (root / "usr/lib/modules").glob(f"*{KERNEL_FLAVOR}")]
    if len(found) != 1:
        raise SystemExit(f"expected one {KERNEL_FLAVOR} kernel, found {found}")
    return found[0]


def has_native_driver(root: Path, kernel: str) -> bool:
    modules = root / "usr/lib/modules" / kernel
    builtin = (modules / "modules.builtin").read_text()
    return "/cec-gpio.ko" in builtin or any((modules / "kernel").rglob("cec-gpio.ko*"))


def build_module(root: Path, kernel: str, folder: Path, name: str) -> Path:
    """Compiles a module against the image's own kernel; returns name.ko."""
    digest = hashlib.sha256()
    for source in sorted(folder.iterdir()):
        digest.update(source.read_bytes())
    built = WORK / f"{name}-{kernel}-{digest.hexdigest()[:12]}.ko"
    if built.exists():
        log(f"reusing the {name} module already built for {kernel}")
        return built
    log(f"building the {name} module for {kernel}")
    with scratch_chroot(root) as chroot:
        shutil.copytree(folder, chroot / "root/module")
        run(
            "chroot", chroot, "sh", "-ec",
            "export DEBIAN_FRONTEND=noninteractive; apt-get update -qq; "
            "apt-get install -y -qq --no-install-recommends make "
            f"linux-headers-{kernel} >/dev/null; "
            f"make -C /usr/src/linux-headers-{kernel} M=/root/module modules; "
            f"strip --strip-debug /root/module/{name}.ko",
            stdout=sys.stderr,
        )  # fmt: skip
        shutil.copy(chroot / f"root/module/{name}.ko", built)
    return built


def fetch_deb(root: Path, package: str) -> Path:
    """Downloads a package from the image's own apt sources; returns the .deb."""
    folder = WORK / "debs"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    log(f"downloading {package}")
    with scratch_chroot(root) as chroot:
        run(
            "chroot", chroot, "sh", "-ec",
            "export DEBIAN_FRONTEND=noninteractive; apt-get update -qq; "
            f"cd /root; apt-get download -qq {package}",
            stdout=sys.stderr,
        )  # fmt: skip
        (found,) = (chroot / "root").glob(f"{package}_*.deb")
        return Path(shutil.copy(found, folder))


def package_installed(root: Path, package: str) -> bool:
    status = subprocess.run(
        ["dpkg-query", f"--admindir={root}/var/lib/dpkg", "-W"]
        + ["-f=${db:Status-Status}", package],
        capture_output=True, text=True, check=False,
    )  # fmt: skip
    return status.stdout == "installed"


# --- Changing the image -----------------------------------------------------


def add_config_block(text: str) -> str:
    """Enables the overlay exactly once; applying it again changes nothing."""
    if CONFIG_BLOCK in text:
        return text
    if "dtoverlay=cec-tap" in text:
        raise SystemExit("config.txt already enables cec-tap in another way")
    return text.rstrip("\n") + "\n\n" + CONFIG_BLOCK


def install(source: Path, target: Path, mode: int) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, target)
    target.chmod(mode)


def public_key(name: str) -> str:
    """Reads one SSH public key from a file, or from standard input for "-"."""
    try:
        text = sys.stdin.read() if name == "-" else Path(name).expanduser().read_text()
    except OSError as error:
        raise argparse.ArgumentTypeError(str(error)) from error
    key = text.strip()
    if "\n" in key or not key.startswith(("ssh-", "ecdsa-", "sk-")):
        raise argparse.ArgumentTypeError(f"{name} is not a single SSH public key")
    return key


def add_agent(root: Path, key: str) -> None:
    """Adds the agent's account: this SSH key, no password, sudo for anything."""
    home = root / "home" / AGENT
    if not home.exists():
        # A system account, so it does not take the user ID that the account
        # made by Raspberry Pi Imager expects.
        run(
            "chroot", root, "useradd", "--system", "--user-group", "--create-home",
            "--shell", "/bin/bash", "--comment", "Coding agent", AGENT,
        )  # fmt: skip
    ssh = home / ".ssh"
    ssh.mkdir(mode=0o700, exist_ok=True)
    keys = ssh / "authorized_keys"
    keys.write_text(key + "\n")
    keys.chmod(0o600)
    run("chroot", root, "chown", "-R", f"{AGENT}:{AGENT}", f"/home/{AGENT}/.ssh")
    sudoers = root / "etc/sudoers.d" / f"010_{AGENT}"
    sudoers.write_text(AGENT_SUDOERS)
    sudoers.chmod(0o440)


def apply(
    root: Path, kernel: str, module: Path | None, mqtt_deb: Path, agent_key: str | None
) -> None:
    """Makes every change to the image. Safe to repeat."""
    if agent_key:
        add_agent(root, agent_key)
    boot = root / "boot/firmware"
    run(
        "dtc", "-@", "-I", "dts", "-O", "dtb",
        "-o", boot / "overlays/cec-tap.dtbo", REPO / "files/cec-tap.dts",
    )  # fmt: skip
    config = boot / "config.txt"
    config.write_text(add_config_block(config.read_text()))
    if module:
        updates = root / "usr/lib/modules" / kernel / "updates"
        install(module, updates / "cec-gpio.ko", 0o644)
        run("depmod", "--basedir", root / "usr", kernel)
    install(REPO / "files/cec-tap", root / "usr/local/bin/cec-tap", 0o755)
    install(
        REPO / "files/60-cec-tap.rules",
        root / "etc/udev/rules.d/60-cec-tap.rules",
        0o644,
    )
    if not package_installed(root, MQTT_PACKAGE):
        # Registered with dpkg, so apt upgrades it like any other package.
        run("dpkg", f"--root={root}", "--install", mqtt_deb, stdout=sys.stderr)
    # What "systemctl enable" does. The unit is skipped until the user creates
    # /etc/cec-tap/mqtt.env, so nothing connects out by default.
    unit = Path("/etc/systemd/system") / MQTT_UNIT
    install(REPO / "files" / MQTT_UNIT, root / unit.relative_to("/"), 0o644)
    wants = root / "etc/systemd/system/multi-user.target.wants" / MQTT_UNIT
    wants.parent.mkdir(parents=True, exist_ok=True)
    wants.unlink(missing_ok=True)
    wants.symlink_to(unit)


def snapshot(root: Path) -> dict[str, str]:
    """Hashes every file, to show exactly what the build changed."""
    result = {}
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            result[str(path.relative_to(root))] = f"-> {path.readlink()}"
        elif path.is_file():
            stat = path.stat()
            result[str(path.relative_to(root))] = (
                f"{stat.st_mode:o} {stat.st_uid}:{stat.st_gid} {sha256(path)}"
            )
    return result


def merged_dtb(root: Path, target: Path) -> Path:
    """Applies the installed overlay to the Zero 2 W device tree."""
    boot = root / "boot/firmware"
    run("fdtoverlay", "-i", boot / DTB, "-o", target, boot / "overlays/cec-tap.dtbo")
    return target


def fdtget(*args) -> list[str]:
    """Reads the device tree; a missing property reads as empty."""
    return subprocess.run(
        ["fdtget", *map(str, args)], capture_output=True, text=True, check=False
    ).stdout.split()


def gpio6_users(dtb: Path, gpio: str, phandle: str) -> list[str]:
    """Lists nodes that use GPIO 6, directly or through a pin group."""
    groups = set()
    for group in fdtget("-l", dtb, gpio):
        if "6" in fdtget("-t", "u", dtb, f"{gpio}/{group}", "brcm,pins"):
            groups.update(fdtget("-t", "x", dtb, f"{gpio}/{group}", "phandle"))
    users = []

    def walk(node: str) -> None:
        for prop in fdtget("-p", dtb, node or "/"):
            is_group = prop.startswith("pinctrl-") and prop != "pinctrl-names"
            is_gpio = prop == "gpios" or prop.endswith(("-gpios", "-gpio"))
            if not (is_group or is_gpio):
                continue
            cells = fdtget("-t", "x", dtb, node or "/", prop)
            if (is_group and groups.intersection(cells)) or (
                is_gpio
                and [phandle, "6"] in [cells[i : i + 2] for i in range(len(cells))]
            ):
                users.append(node)
        for child in fdtget("-l", dtb, node or "/"):
            walk(f"{node}/{child}")

    walk("")
    return users


def verify_agent(root: Path, agent_key: str | None) -> None:
    """Checks the agent's account, or that there is none."""
    accounts = (root / "etc/passwd").read_text().splitlines()
    found = any(line.startswith(f"{AGENT}:") for line in accounts)
    if not agent_key:
        check(not found, "the image has no agent account")
        return
    check(found, f"the image has the account {AGENT}")
    keys = root / "home" / AGENT / ".ssh/authorized_keys"
    check(keys.read_text() == agent_key + "\n", "it accepts only the given SSH key")
    shadow = (root / "etc/shadow").read_text().splitlines()
    (entry,) = (line for line in shadow if line.startswith(f"{AGENT}:"))
    check(entry.split(":")[1].startswith("!"), "it has no password")
    run("chroot", root, "visudo", "--check", "--quiet")
    allowed = output("chroot", root, "runuser", "-u", AGENT, "--", "sudo", "-n", "id")
    check(allowed.startswith("uid=0(root)"), "it can use sudo without a password")


def verify(root: Path, kernel: str, agent_key: str | None) -> None:
    """Checks the finished image without booting it."""
    verify_agent(root, agent_key)
    boot = root / "boot/firmware"
    config = (boot / "config.txt").read_text()
    check(config.count("dtoverlay=cec-tap") == 1, "config.txt enables the tap once")
    check("dtoverlay=vc4-kms-v3d" in config, "config.txt still enables KMS video")

    dtb = merged_dtb(root, WORK / "merged.dtb")
    cells = output("fdtget", "-t", "x", dtb, "/cec-tap", "cec-gpios").split()
    gpio = output("fdtget", dtb, "/__symbols__", "gpio")
    phandle = output("fdtget", "-t", "x", dtb, gpio, "phandle")
    compatible = output("fdtget", dtb, gpio, "compatible")
    check(
        cells == [phandle, "6", "6"] and "bcm2835-gpio" in compatible,
        f"overlay resolves to {gpio} ({compatible}), cells 6 6",
    )

    users = gpio6_users(dtb, gpio, phandle)
    check(users == ["/cec-tap"], f"only the tap uses GPIO 6: {users}")
    early = [
        line
        for line in config.splitlines()
        if line.startswith(("gpio=", "dtparam=", "dtoverlay=", "enable_dpi"))
    ]
    log(f"active GPIO, dtparam and dtoverlay lines: {early}")
    check(
        not any(line.startswith(("gpio=", "enable_dpi")) for line in early),
        "no early boot setting drives GPIO pins",
    )

    alias = output(
        "modprobe", "--dirname", root / "usr", "--set-version", kernel,
        "--show-depends", "of:Ncec-tapT(null)Ccec-gpio",
    )  # fmt: skip
    check(
        "cec-gpio.ko" in alias and "/cec.ko" in alias,
        "the device alias autoloads cec-gpio and cec",
    )
    check((root / "usr/bin/cec-ctl").exists(), "cec-ctl is installed")

    unit = root / "etc/systemd/system" / MQTT_UNIT
    wants = root / "etc/systemd/system/multi-user.target.wants" / MQTT_UNIT
    check(
        unit.is_file()
        and "ConditionPathExists=/etc/cec-tap/mqtt.env" in unit.read_text(),
        "the MQTT service is installed and conditional on its config file",
    )
    check(
        wants.is_symlink()
        and wants.readlink() == Path("/etc/systemd/system") / MQTT_UNIT,
        "the MQTT service is enabled",
    )
    check(
        not (root / "etc/cec-tap/mqtt.env").exists(),
        "the image has no MQTT config, so no credentials and no connection",
    )
    check(package_installed(root, MQTT_PACKAGE), f"{MQTT_PACKAGE} is installed (dpkg)")
    run(
        "chroot", root, "python3", "-I", "-c",
        "import paho.mqtt.client as m; assert m.CallbackAPIVersion.VERSION2",
    )  # fmt: skip
    log("ok: paho-mqtt 2.x imports inside the image")
    verified = subprocess.run(
        ["systemd-analyze", "verify", f"--root={root}", unit.relative_to(root)],
        capture_output=True, text=True, check=False,
    )  # fmt: skip
    problems = verified.stderr.strip() or "no complaints"
    check(verified.returncode == 0, f"systemd-analyze verify of the unit: {problems}")


# --- Commands ---------------------------------------------------------------


def fetch_stock() -> Path:
    stock = REPO / "cache" / STOCK_NAME
    if not stock.exists():
        log(f"downloading {STOCK_URL}")
        stock.parent.mkdir(exist_ok=True)
        partial = stock.with_suffix(".partial")
        with urllib.request.urlopen(STOCK_URL) as response, open(partial, "wb") as f:
            shutil.copyfileobj(response, f)
        partial.rename(stock)
    check(sha256(stock) == XZ_SHA256, "stock image matches the pinned checksum")
    return stock


def write_manifest(folder: Path, image: Path, raw_size: int, raw_sha: str) -> Path:
    """Writes the file that lets Raspberry Pi Imager customize this image."""
    name = image.name.removesuffix(".img.xz")
    manifest = folder / f"{name}.rpi-imager-manifest"
    today = datetime.date.today().isoformat()
    icons = "https://downloads.raspberrypi.com"
    content = {
        "imager": {
            "devices": [
                {
                    "name": "Raspberry Pi Zero 2 W",
                    "tags": ["pi3-64bit"],
                    "icon": f"{icons}/imager/icons/RPi_Zero_2_W.png",
                    "description": "Raspberry Pi Zero 2 W",
                    "matching_type": "inclusive",
                    "capabilities": [],
                }
            ]
        },
        "os_list": [
            {
                "name": f"{name} ({today})",
                "description": f"Raspberry Pi OS Lite {RELEASE} + CEC tap",
                "icon": f"{icons}/raspios_armhf/Raspberry_Pi_OS_(32-bit).png",
                "url": image.as_uri(),
                "extract_size": raw_size,
                "extract_sha256": raw_sha,
                "image_download_size": image.stat().st_size,
                "image_download_sha256": sha256(image),
                "release_date": today,
                "init_format": INIT_FORMAT,
                "devices": ["pi3-64bit"],
                "capabilities": [],
            }
        ],
    }
    manifest.write_text(json.dumps(content, indent=2) + "\n")
    return manifest


def build(agent_key: str | None) -> None:
    stock = fetch_stock()
    WORK.mkdir(parents=True, exist_ok=True)
    raw = WORK / "cec-tap.img"
    log("unpacking the stock image")
    with raw.open("wb") as f:
        run("xz", "--decompress", "--stdout", "--threads=0", stock, stdout=f)

    with mounted(raw, WORK / "root", read_only=True) as root:
        kernel = kernel_version(root)
        native = has_native_driver(root, kernel)
        log(f"kernel {kernel}; ships its own cec-gpio driver: {native}")
        module = None
        if not native:
            module = build_module(root, kernel, REPO / "module", "cec-gpio")
        mqtt_deb = fetch_deb(root, MQTT_PACKAGE)
        before = snapshot(root)

    with mounted(raw, WORK / "root") as root:
        apply(root, kernel, module, mqtt_deb, agent_key)
        once = snapshot(root)
        apply(root, kernel, module, mqtt_deb, agent_key)
        # modules.*.bin are rewritten by depmod but must come out the same.
        check(snapshot(root) == once, "applying the change twice changes nothing")
        changed = [p for p, state in once.items() if state != before.get(p)]
        check(not before.keys() - once.keys(), "no stock file was removed")
        log("files added or changed:\n    " + "\n    ".join(changed))
        verify(root, kernel, agent_key)

    log("compressing")
    folder = REPO / "out"
    folder.mkdir(exist_ok=True)
    # Its own name, so an image with a login in it is not published by mistake.
    name = "cec-tap-agent" if agent_key else "cec-tap"
    image = folder / f"{name}.img.xz"
    raw_size, raw_sha = raw.stat().st_size, sha256(raw)
    run("xz", "--compress", "--keep", "--force", "--threads=0", "-3", raw)
    shutil.copyfile(raw.with_name("cec-tap.img.xz"), image)
    manifest = write_manifest(folder, image, raw_size, raw_sha)
    sums = "SHA256SUMS-agent" if agent_key else "SHA256SUMS"
    (folder / sums).write_text(f"{sha256(image)}  {image.name}\n")
    log(f"built {image}")
    log(f"flash with {manifest}")


def in_vm(command: str, agent_key: str | None) -> int:
    """On a Mac, runs this script as root in the Lima VM."""
    if not shutil.which("limactl"):
        raise SystemExit("Lima is not installed; run: brew install lima")
    if VM not in output("limactl", "list", "--quiet").split():
        log("creating the build VM (one time, about 2 minutes)")
        run(
            "limactl", "create", "--yes", "--name", VM,
            "--mount-only", f"{REPO}:w", REPO / "lima/cec-tap.yaml",
        )  # fmt: skip
    if output("limactl", "list", "--format", "{{.Status}}", VM) != "Running":
        log("starting the build VM")
        run("limactl", "start", "--yes", VM)
    shell = ["limactl", "shell", "--workdir", str(REPO), VM]
    shell += ["sudo", "python3", "./build.py", command]
    if not agent_key:
        return subprocess.run(shell, check=False).returncode
    # The VM cannot see the key file, so the key goes in on standard input.
    shell += ["--agent-key", "-"]
    return subprocess.run(shell, input=agent_key, text=True, check=False).returncode


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "command", nargs="?", choices=["build", "boot-test"], default="build"
    )
    parser.add_argument(
        "--agent-key", type=public_key, metavar="FILE",
        help=f"SSH public key for a coding agent's account, {AGENT!r}, with full sudo",
    )  # fmt: skip
    args = parser.parse_args()
    if args.agent_key and args.command != "build":
        parser.error("--agent-key only applies to build")
    if platform.system() == "Darwin":
        return in_vm(args.command, args.agent_key)
    start = time.monotonic()
    if args.command == "build":
        build(args.agent_key)
    else:
        sys.path.insert(0, str(REPO / "tests"))
        sys.modules["build"] = sys.modules["__main__"]
        import boot_test  # pylint: disable=import-outside-toplevel

        boot_test.main()
    log(f"finished in {time.monotonic() - start:.0f} s")
    return 0


if __name__ == "__main__":
    sys.exit(main())
