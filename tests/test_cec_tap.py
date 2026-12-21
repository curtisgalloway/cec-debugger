# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Tests for the cec-tap helper, using fake sysfs trees. Runs anywhere."""

import importlib.machinery
import importlib.util
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

HELPER = Path(__file__).parent.parent / "files/cec-tap"


def _load():
    sys.dont_write_bytecode = True
    loader = importlib.machinery.SourceFileLoader("cec_tap", str(HELPER))
    spec = importlib.util.spec_from_loader("cec_tap", loader)
    module = importlib.util.module_from_spec(spec)
    sys.modules["cec_tap"] = module
    loader.exec_module(module)
    return module


cec_tap = _load()
HDMI = ("vc4_hdmi", "hdmi@7e902000")
TAP = ("cec-gpio", "cec-tap")


class SelectionTest(unittest.TestCase):
    """Adapter selection must depend on identity, never on numbering."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.sysfs = Path(tmp.name)
        (self.sysfs / "bus/cec/devices").mkdir(parents=True)

    def add(self, number, driver, node):
        device = self.sysfs / f"devices/platform/{node}-{number}"
        (device / f"cec{number}").mkdir(parents=True)
        drivers = self.sysfs / "bus/platform/drivers" / driver
        drivers.mkdir(parents=True, exist_ok=True)
        of_node = self.sysfs / "firmware/devicetree/base" / node
        of_node.mkdir(parents=True, exist_ok=True)
        (device / "driver").symlink_to(drivers)
        (device / "of_node").symlink_to(of_node)
        link = self.sysfs / f"bus/cec/devices/cec{number}"
        link.symlink_to(device / f"cec{number}")

    def assert_fails(self, text):
        with self.assertRaises(cec_tap.TapError) as caught:
            cec_tap.find_tap(self.sysfs)
        self.assertEqual(caught.exception.status, cec_tap.EXIT_MISSING)
        self.assertIn(text, str(caught.exception))

    def test_native_hdmi_first(self):
        self.add(0, *HDMI)
        self.add(1, *TAP)
        self.assertEqual(cec_tap.find_tap(self.sysfs).name, "cec1")

    def test_numbers_swapped(self):
        self.add(0, *TAP)
        self.add(1, *HDMI)
        self.assertEqual(cec_tap.find_tap(self.sysfs).name, "cec0")

    def test_other_cec_gpio_adapter_is_not_the_tap(self):
        self.add(0, "cec-gpio", "other-cec")
        self.add(1, *TAP)
        self.assertEqual(cec_tap.find_tap(self.sysfs).name, "cec1")

    def test_overlay_missing(self):
        self.add(0, *HDMI)
        self.assert_fails("overlay is not loaded")
        self.assert_fails("/dev/cec0 (driver vc4_hdmi")

    def test_driver_missing(self):
        (self.sysfs / "firmware/devicetree/base/cec-tap").mkdir(parents=True)
        self.assert_fails("driver is not loaded")

    def test_gpio_conflict(self):
        (self.sysfs / "firmware/devicetree/base/cec-tap").mkdir(parents=True)
        (self.sysfs / "bus/platform/drivers/cec-gpio").mkdir(parents=True)
        self.assert_fails("did not attach")

    def test_ambiguous(self):
        self.add(0, *TAP)
        self.add(1, *TAP)
        self.assert_fails("2 adapters match")


class StateTest(unittest.TestCase):

    def test_accepts_unconfigured_pin_monitor(self):
        cec_tap.check_state("/dev/cec1", cec_tap.CEC_CAP_MONITOR_PIN, 0)

    def test_rejects_missing_capability(self):
        with self.assertRaisesRegex(cec_tap.TapError, "pin monitoring"):
            cec_tap.check_state("/dev/cec1", 0, 0)

    def test_rejects_claimed_address(self):
        with self.assertRaisesRegex(cec_tap.TapError, "0x0010"):
            cec_tap.check_state("/dev/cec1", cec_tap.CEC_CAP_MONITOR_PIN, 0x10)


HEADER = "# cec-ctl --store-pin\n# version 1\n# phys_addr f.f.f.f\n"


class RecordTest(unittest.TestCase):
    """record() against a stand-in for cec-ctl."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.output = Path(tmp.name) / "trace.pin"
        for name, value in (
            ("need_cec_ctl", "cec-ctl"),
            ("open_tap", "/dev/cec1"),
        ):
            patcher = mock.patch.object(cec_tap, name, return_value=value)
            patcher.start()
            self.addCleanup(patcher.stop)

    def record(self, trace, seconds=1):
        def fake(command):
            self.command = command
            self.output.write_text(trace)
            return False

        with mock.patch.object(cec_tap, "run_monitor", side_effect=fake):
            return cec_tap.record(seconds, self.output)

    def test_traffic(self):
        trace = HEADER + "1.0 0x1\n2.0 0x0\n2.1 0x1\n"
        self.assertEqual(self.record(trace), cec_tap.EXIT_OK)
        self.assertEqual(
            self.command,
            ["cec-ctl", "-d", "/dev/cec1", "--monitor-pin", "--monitor-time", "1"]
            + ["--store-pin", str(self.output)],
        )

    def test_silent_bus_is_not_success(self):
        self.assertEqual(self.record(HEADER + "1.0 0x1\n"), cec_tap.EXIT_SILENT)
        self.assertTrue(self.output.exists())

    def test_monitor_never_started(self):
        with self.assertRaises(cec_tap.TapError) as caught:
            self.record("")
        self.assertEqual(caught.exception.status, cec_tap.EXIT_MONITOR)
        self.assertFalse(self.output.exists())

    def test_stopped_early(self):
        with self.assertRaisesRegex(cec_tap.TapError, "partial"):
            self.record(HEADER + "1.0 0x1\n2.0 0x0\n", seconds=60)
        self.assertTrue(self.output.exists())

    def test_never_overwrites(self):
        self.output.write_text("precious")
        with self.assertRaises(cec_tap.TapError) as caught:
            self.record(HEADER)
        self.assertEqual(caught.exception.status, cec_tap.EXIT_USAGE)
        self.assertEqual(self.output.read_text(), "precious")

    def test_dropped_events_counted(self):
        summary = cec_tap.summarize(HEADER + "1.0 0x1\n2.0 0x10000\n")
        self.assertEqual((summary.dropped, summary.edges), (1, 1))


def _trace(*pulses, start=100.0):
    """Builds trace lines from (level, microseconds) pulses."""
    lines, when = [], start
    for level, usecs in pulses:
        lines.append(f"{when:.6f} 0x{level}\n")
        when += usecs / 1e6
    lines.append(f"{when:.6f} 0x1\n")
    return lines


def _pulses(text):
    events = [line.split() for line in text.splitlines() if line[:1].isdigit()]
    return [
        (int(a[1], 16), round((float(b[0]) - float(a[0])) * 1e6))
        for a, b in zip(events, events[1:])
    ]


class DeglitchTest(unittest.TestCase):
    """The ringing filter drops short pulses and nothing else."""

    def test_clean_trace_unchanged(self):
        text = (Path(__file__).parent / "data/simulated.pin").read_text()
        self.assertEqual(cec_tap.deglitch(text), (text, 0))

    def test_header_and_state_lines_kept(self):
        text = HEADER + "99.0 0x10 0xffff 0x0000\n" + "".join(_trace((0, 600)))
        self.assertEqual(cec_tap.deglitch(text), (text, 0))

    def test_ringing_on_rising_edge_removed(self):
        # Seen on a real bus: a "0" bit whose release rings, L1591 H55 L5 H749.
        text = "".join(
            _trace((1, 5000), (0, 1591), (1, 55), (0, 5), (1, 749), (0, 600))
        )
        clean, removed = cec_tap.deglitch(text)
        self.assertEqual(removed, 1)
        self.assertEqual(_pulses(clean), [(1, 5000), (0, 1651), (1, 749), (0, 600)])

    def test_repeated_ringing_removed(self):
        # Also seen: H5 L7 H45 L8 H754 after a low.
        text = "".join(
            _trace((1, 5000), (0, 1580), (1, 5), (0, 7), (1, 45), (0, 8), (1, 754))
        )
        clean, removed = cec_tap.deglitch(text)
        self.assertEqual(removed, 2)
        self.assertEqual(_pulses(clean), [(1, 5000), (0, 1645), (1, 754)])

    def test_shortest_real_pulse_kept(self):
        text = "".join(_trace((1, 5000), (0, 400), (1, 2000)))
        self.assertEqual(cec_tap.deglitch(text), (text, 0))

    def test_stream_holds_only_the_newest_edge(self):
        glitches = cec_tap.Deglitcher()
        lines = _trace((1, 5000), (0, 600), (1, 9), (0, 3), (1, 900))
        self.assertEqual(glitches.feed(lines[0]), [])
        self.assertEqual(glitches.feed(lines[1]), [lines[0]])
        self.assertEqual(glitches.feed(lines[2]), [lines[1]])
        self.assertEqual(glitches.feed(lines[3]), [])
        self.assertEqual(glitches.feed(lines[4]), [])
        self.assertEqual(glitches.flush(), [lines[4]])
        self.assertEqual(glitches.removed, 1)

    def test_pump_matches_whole_file_filter(self):
        text = HEADER + "".join(
            _trace((1, 5000), (0, 1591), (1, 55), (0, 5), (1, 749), (0, 600))
        )
        sent = []
        analyzer = mock.Mock(send=sent.extend)
        read_end, write_end = os.pipe()
        os.write(write_end, text.encode())
        os.close(write_end)
        cec_tap.pump(read_end, analyzer, raw=False)
        os.close(read_end)
        self.assertEqual("".join(sent), cec_tap.deglitch(text)[0])


class FakeAnalyzer:
    """Stands in for cec-ctl --analyze-pin; records what it was sent."""

    sent: list[str] = []

    def __init__(self, cec_ctl, warnings):
        del cec_ctl
        self.warnings = warnings

    def send(self, lines):
        FakeAnalyzer.sent.append("".join(lines))

    def finish(self):
        return 0


class DecodeTest(unittest.TestCase):
    """decode filters unless --raw, and hides warnings unless --warnings."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.trace = Path(tmp.name) / "t.pin"
        self.trace.write_text(
            "".join(_trace((1, 5000), (0, 600), (1, 9), (0, 3), (1, 900)))
        )
        FakeAnalyzer.sent = []
        for patcher in (
            mock.patch.object(cec_tap, "need_cec_ctl", return_value="cec-ctl"),
            mock.patch.object(cec_tap, "Analyzer", FakeAnalyzer),
            mock.patch("sys.stderr"),
        ):
            patcher.start()
            self.addCleanup(patcher.stop)

    def test_filters_by_default(self):
        self.assertEqual(cec_tap.main(["decode", str(self.trace)]), cec_tap.EXIT_OK)
        self.assertEqual(len(_pulses(FakeAnalyzer.sent[0])), 3)

    def test_raw_skips_filter(self):
        self.assertEqual(cec_tap.main(["decode", "--raw", str(self.trace)]), 0)
        self.assertEqual(FakeAnalyzer.sent[0], self.trace.read_text())


class WarningFilterTest(unittest.TestCase):
    """The analyzer's printer hides warning lines unless asked."""

    def run_printer(self, output, warnings):
        analyzer = cec_tap.Analyzer.__new__(cec_tap.Analyzer)
        analyzer.warnings = warnings
        analyzer.hidden = 0
        analyzer.process = mock.Mock(stdout=iter(output))
        with mock.patch("sys.stdout") as stdout:
            analyzer._print()  # pylint: disable=protected-access
        return "".join(c.args[0] for c in stdout.write.call_args_list), analyzer.hidden

    OUTPUT = [
        "Transmit from TV to all (0 to 15):\n",
        "\n",
        "1.0: warn: low drive for 3.71 ms\n",
        "\n",
        "1.1: rx 0xa2 ACK (warn: spurious byte)\n",
    ]

    def test_hidden_by_default(self):
        printed, hidden = self.run_printer(self.OUTPUT, warnings=False)
        self.assertEqual(
            printed,
            "Transmit from TV to all (0 to 15):\n\n"
            "1.1: rx 0xa2 ACK (warn: spurious byte)\n",
        )
        self.assertEqual(hidden, 1)

    def test_shown_on_request(self):
        printed, hidden = self.run_printer(self.OUTPUT, warnings=True)
        self.assertEqual(printed, "".join(self.OUTPUT))
        self.assertEqual(hidden, 0)


class CommandLineTest(unittest.TestCase):

    def test_needs_root(self):
        with mock.patch.object(os, "geteuid", return_value=1000):
            with mock.patch.object(cec_tap, "need_cec_ctl"):
                self.assertEqual(cec_tap.main(["watch"]), cec_tap.EXIT_NEEDS_ROOT)

    def test_decode_missing_file(self):
        self.assertEqual(cec_tap.main(["decode", "/nonexistent"]), cec_tap.EXIT_USAGE)


if __name__ == "__main__":
    unittest.main()
