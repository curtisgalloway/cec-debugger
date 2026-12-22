# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Tests for the cec-tap helper, using fake sysfs trees. Runs anywhere."""

import importlib.machinery
import importlib.util
import json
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

    def _quiet_after(self, *pulses):
        glitches = cec_tap.Deglitcher()
        for line in _trace(*pulses):
            glitches.feed(line)
        glitches.flush()
        return glitches

    def test_end_of_bit_after_data_bit(self):
        # A "1" bit: 0.6 ms low, so the bit ends 1.8 ms after the rising edge.
        glitches = self._quiet_after((1, 5000), (0, 600))
        (marker,) = glitches.end_of_bit()
        when, level = marker.split()
        self.assertAlmostEqual(float(when), 100.0074, places=7)
        self.assertEqual(level, "0x1")
        self.assertEqual(glitches.end_of_bit(), [])

    def test_end_of_bit_after_start_bit(self):
        glitches = self._quiet_after((1, 5000), (0, 3700))
        (marker,) = glitches.end_of_bit()
        self.assertAlmostEqual(float(marker.split()[0]), 100.0095, places=7)

    def test_cec_ctl_copy_of_marker_dropped(self):
        glitches = self._quiet_after((1, 5000), (0, 600))
        glitches.end_of_bit()
        self.assertEqual(glitches.feed("100.007400000 0x1\n"), [])
        # The next frame's falling edge still goes through.
        self.assertEqual(glitches.feed("110.0 0x0\n"), [])
        self.assertEqual(glitches.flush(), ["110.0 0x0\n"])

    def test_no_marker_when_cec_ctl_wrote_one(self):
        glitches = self._quiet_after((1, 5000), (0, 600))
        self.assertEqual(glitches.feed("100.007400000 0x1\n"), ["100.007400000 0x1\n"])
        self.assertEqual(glitches.end_of_bit(), [])

    def test_no_marker_while_an_edge_is_held(self):
        glitches = cec_tap.Deglitcher()
        for line in _trace((1, 5000), (0, 600)):
            glitches.feed(line)
        self.assertEqual(glitches.end_of_bit(), [])

    def test_no_marker_after_long_low(self):
        glitches = self._quiet_after((1, 5000), (0, 9000))
        self.assertEqual(glitches.end_of_bit(), [])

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


def _parse(text, clock=lambda: 1767225600.0):
    frames = []
    parser = cec_tap.FrameParser(frames.append, clock)
    for line in text.splitlines(keepends=True):
        parser.feed(line)
    parser.flush()
    return frames


def _by_bytes(frames, data):
    found = [f for f in frames if ":".join(f"{b:02x}" for b in f.data) == data]
    assert found, data
    return found


class FrameParserTest(unittest.TestCase):
    """Frames from a real capture, as cec-ctl --analyze-pin printed them."""

    @classmethod
    def setUpClass(cls):
        text = (Path(__file__).parent / "data/analyze-sample.txt").read_text()
        cls.frames = _parse(text)

    def test_counts(self):
        # 79 rx lines end with EOM; two more frames broke off before theirs.
        self.assertEqual(len(self.frames), 81)
        self.assertEqual(sum(not f.complete for f in self.frames), 2)

    def test_broadcast_with_fields(self):
        frame = _by_bytes(self.frames, "0f:84:00:00:00")[0]
        self.assertEqual(
            json.loads(frame.to_json()),
            {
                "ack": True,
                "bytes": "0f:84:00:00:00",
                "complete": True,
                "fields": {"phys-addr": "0.0.0.0", "prim-devtype": "tv (0x00)"},
                "from": 0,
                "from_name": "TV",
                "message": "REPORT_PHYSICAL_ADDR",
                "opcode": "0x84",
                "time": "2026-01-01T00:00:00.000Z",
                "to": 15,
                "to_name": "All",
            },
        )

    def test_poll_that_was_not_acked(self):
        frame = json.loads(_by_bytes(self.frames, "00")[0].to_json())
        self.assertEqual(
            (frame["message"], frame["opcode"], frame["ack"], frame["fields"]),
            ("POLL", None, False, {}),
        )
        self.assertEqual((frame["from"], frame["to"]), (0, 0))

    def test_frame_without_a_field_block(self):
        frame = json.loads(_by_bytes(self.frames, "40:83")[0].to_json())
        self.assertEqual(frame["message"], "GIVE_PHYSICAL_ADDR")
        self.assertEqual(frame["opcode"], "0x83")
        self.assertEqual(frame["fields"], {})
        self.assertEqual(frame["from_name"], "Playback Device 1")
        self.assertEqual((frame["from"], frame["to"]), (4, 0))

    def test_fields_and_a_second_field_block_line(self):
        frame = json.loads(
            _by_bytes(self.frames, "50:a0:08:00:46:f2:49:00:40")[0].to_json()
        )
        self.assertEqual(frame["message"], "VENDOR_COMMAND_WITH_ID")
        self.assertEqual(
            frame["fields"],
            {
                "vendor-id": "0x080046 (Sony)",
                "vendor-specific-data": "0xf2 0x49 0x00 0x40",
            },
        )

    def test_a_frame_that_broke_off_is_published_incomplete(self):
        frame = json.loads(_by_bytes(self.frames, "0f:84")[0].to_json())
        self.assertFalse(frame["complete"])
        self.assertEqual(frame["message"], "REPORT_PHYSICAL_ADDR")
        # The next frame, which restarted the broadcast, is whole.
        self.assertTrue(_by_bytes(self.frames, "0f:84:00:00:00")[0].complete)

    def test_frame_waits_for_its_field_block_but_not_forever(self):
        frames = []
        parser = cec_tap.FrameParser(frames.append)
        parser.feed("1.0: rx 0x4f ACK (broadcast): Playback Device 1 to All\n")
        parser.feed("1.1: rx 0x82 EOM ACK (broadcast): ACTIVE_SOURCE\n")
        parser.feed("\n")
        self.assertEqual(frames, [])
        parser.flush_stale(60, 60)
        self.assertEqual(frames, [])
        parser.flush_stale(0, 0)
        self.assertEqual([f.message for f in frames], ["ACTIVE_SOURCE"])

    def test_silent_broken_frame_is_flushed(self):
        frames = []
        parser = cec_tap.FrameParser(frames.append)
        parser.feed("1.0: rx 0x4f ACK (broadcast): Playback Device 1 to All\n")
        parser.flush_stale(0, 60)
        self.assertEqual(frames, [])
        parser.flush_stale(0, 0)
        self.assertEqual([f.complete for f in frames], [False])

    def test_unknown_opcode_has_no_name(self):
        frames = _parse(
            "1.0: rx 0x40 ACK: Playback Device 1 to TV\n" "1.1: rx 0xee EOM ACK\n\n"
        )
        frame = json.loads(frames[0].to_json())
        self.assertEqual((frame["message"], frame["opcode"]), (None, "0xee"))

    def test_output_is_compact_and_sorted(self):
        text = self.frames[0].to_json()
        self.assertNotIn('", "', text)
        self.assertNotIn('": ', text)
        keys = list(json.loads(text))
        self.assertEqual(keys, sorted(keys))


def _write_config(directory, text, mode=0o600):
    path = Path(directory) / "mqtt.env"
    path.write_text(text)
    path.chmod(mode)
    return path


GOOD = "MQTT_HOST=broker.example\nMQTT_USERNAME=tap\nMQTT_PASSWORD=s3cret-pw\n"


class MqttConfigTest(unittest.TestCase):

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name

    def load(self, text, mode=0o600):
        return cec_tap.load_mqtt_config(_write_config(self.dir, text, mode))

    def assert_refused(self, text="", mode=0o600, mentions=""):
        with self.assertRaises(cec_tap.TapError) as caught:
            self.load(text, mode)
        self.assertEqual(caught.exception.status, cec_tap.EXIT_MISSING)
        self.assertNotIn("s3cret-pw", str(caught.exception))
        self.assertIn(mentions, str(caught.exception))

    def test_defaults_with_tls(self):
        config = self.load("# a comment\n\n" + GOOD)
        self.assertEqual(
            (config.host, config.username, config.password, config.port),
            ("broker.example", "tap", "s3cret-pw", 8883),
        )
        self.assertEqual((config.tls, config.topic), (True, "cec-tap"))

    def test_plain_port_when_tls_is_off(self):
        config = self.load(GOOD + "MQTT_TLS=false\n")
        self.assertEqual((config.tls, config.port), (False, 1883))

    def test_explicit_port_and_topic(self):
        config = self.load(GOOD + "MQTT_PORT=9001\nMQTT_TOPIC=lab/cec\n")
        self.assertEqual((config.port, config.topic), (9001, "lab/cec"))

    def test_password_may_contain_equals_and_hash(self):
        config = self.load("MQTT_HOST=h\nMQTT_USERNAME=u\nMQTT_PASSWORD=a=b#c\n")
        self.assertEqual(config.password, "a=b#c")

    def test_password_not_in_repr(self):
        self.assertNotIn("s3cret-pw", repr(self.load(GOOD)))

    def test_missing_file(self):
        with self.assertRaisesRegex(cec_tap.TapError, "does not exist"):
            cec_tap.load_mqtt_config(Path(self.dir) / "absent.env")

    def test_group_or_world_readable(self):
        for mode in (0o640, 0o604, 0o644):
            self.assert_refused(GOOD, mode, "readable by other users")

    def test_stricter_mode_is_fine(self):
        self.assertEqual(self.load(GOOD, 0o400).host, "broker.example")

    def test_missing_keys_are_named(self):
        self.assert_refused(
            "MQTT_HOST=h\nMQTT_PASSWORD=s3cret-pw\n", mentions="MQTT_USERNAME"
        )
        self.assert_refused(
            "MQTT_HOST=\nMQTT_USERNAME=u\nMQTT_PASSWORD=s3cret-pw\n",
            mentions="MQTT_HOST",
        )

    def test_bad_values_never_echo_the_password(self):
        self.assert_refused(GOOD + "MQTT_TLS=maybe\n", mentions="MQTT_TLS")
        self.assert_refused(GOOD + "MQTT_PORT=http\n", mentions="MQTT_PORT")
        self.assert_refused(GOOD + "MQTT_TOPIC=a/#\n", mentions="MQTT_TOPIC")
        self.assert_refused(GOOD + "s3cret-pw\n", mentions="line 4")


class FakeClient:
    """Stands in for a paho client."""

    def __init__(self):
        self.published = []
        self.calls = []

    def publish(self, topic, payload, qos=0, retain=False):
        self.published.append((topic, payload, qos, retain))
        return mock.Mock()

    def disconnect(self):
        self.calls.append("disconnect")

    def loop_stop(self):
        self.calls.append("loop_stop")


FRAME_LINES = (
    "1.0: rx 0x4f ACK (broadcast): Playback Device 1 to All\n"
    "1.1: rx 0x84 ACK (broadcast): REPORT_PHYSICAL_ADDR\n"
    "1.2: rx 0x10 ACK (broadcast)\n"
    "1.3: rx 0x00 ACK (broadcast)\n"
    "1.4: rx 0x04 EOM ACK (broadcast)\n"
    "\n"
    "Transmit from Playback Device 1 to all (4 to 15):\n"
    "REPORT_PHYSICAL_ADDR (0x84):\n"
    "\tphys-addr: 1.0.0.0\n"
    "\n"
)


class FramePublisherTest(unittest.TestCase):

    def setUp(self):
        self.client = FakeClient()
        self.publisher = cec_tap.FramePublisher(self.client, "lab/cec")
        patcher = mock.patch.object(cec_tap, "log")
        self.log = patcher.start()
        self.addCleanup(patcher.stop)

    def connect(self):
        self.publisher.on_connect(
            self.client, None, {}, mock.Mock(is_failure=False), None
        )

    def feed(self, text=FRAME_LINES):
        for line in text.splitlines(keepends=True):
            self.publisher.feed_line(line)
        self.publisher.tick()

    def test_connect_announces_online_retained(self):
        self.connect()
        self.assertEqual(self.client.published, [("lab/cec/status", "online", 1, True)])

    def test_frame_becomes_one_publish(self):
        self.connect()
        self.client.published.clear()
        self.feed()
        self.publisher.parser.flush()
        self.assertEqual(len(self.client.published), 1)
        topic, payload, qos, retain = self.client.published[0]
        self.assertEqual((topic, qos, retain), ("lab/cec/frames", 0, False))
        body = json.loads(payload)
        self.assertEqual(body["bytes"], "4f:84:10:00:04")
        self.assertEqual(body["fields"], {"phys-addr": "1.0.0.0"})
        self.assertEqual(body["message"], "REPORT_PHYSICAL_ADDR")

    def test_frames_dropped_and_counted_while_disconnected(self):
        self.feed()
        self.feed()
        self.publisher.parser.flush()
        self.assertEqual(self.client.published, [])
        self.assertEqual(self.publisher.dropped, 2)
        self.connect()
        self.assertEqual(self.publisher.dropped, 0)
        self.assertIn("dropped 2 frames", self.log.call_args.args[0])

    def test_broker_outage_in_the_middle(self):
        self.connect()
        self.publisher.on_disconnect(self.client, None, None, "lost", None)
        self.feed()
        self.assertEqual(self.publisher.dropped, 1)
        self.assertFalse(self.publisher.connected)

    def test_refused_connection_is_logged_not_fatal(self):
        refused = mock.Mock(is_failure=True)
        refused.__str__ = lambda _: "Not authorized"
        self.publisher.on_connect(self.client, None, {}, refused, None)
        self.assertFalse(self.publisher.connected)
        self.assertIn("Not authorized", self.log.call_args.args[0])

    def test_repeated_refusals_are_logged_once(self):
        refused = mock.Mock(is_failure=True)
        for _ in range(3):
            self.publisher.on_connect(self.client, None, {}, refused, None)
            self.publisher.on_disconnect(self.client, None, None, "x", None)
        self.assertEqual(self.log.call_count, 1)

    def test_unreachable_broker_is_logged_once_with_a_hint(self):
        self.publisher.where = "broker.example:8883"
        self.publisher.tls = True
        for _ in range(3):
            self.publisher.on_connect_fail(self.client, None)
        self.assertEqual(self.log.call_count, 1)
        self.assertIn("broker.example:8883", self.log.call_args.args[0])
        self.assertIn("certificate", self.log.call_args.args[0])

    def test_frames_are_never_logged(self):
        self.connect()
        self.feed()
        self.publisher.parser.flush()
        for call in self.log.call_args_list:
            self.assertNotIn("4f:84", call.args[0])

    def test_finish_says_offline_and_closes(self):
        self.connect()
        self.client.published.clear()
        self.publisher.finish()
        self.assertEqual(
            self.client.published, [("lab/cec/status", "offline", 1, True)]
        )
        self.assertEqual(self.client.calls, ["disconnect", "loop_stop"])

    def test_clean_shutdown_does_not_say_retrying(self):
        self.connect()
        self.publisher.finish()
        self.publisher.on_disconnect(self.client, None, None, "Normal", None)
        self.assertNotIn("retrying", self.log.call_args.args[0])

    def test_finish_while_disconnected_publishes_nothing(self):
        self.publisher.finish()
        self.assertEqual(self.client.published, [])
        self.assertEqual(self.client.calls, ["disconnect", "loop_stop"])

    def test_parser_bug_does_not_escape(self):
        self.publisher.parser = mock.Mock(feed=mock.Mock(side_effect=KeyError("x")))
        self.publisher.feed_line("anything\n")
        self.assertIn("KeyError", self.log.call_args.args[0])


class PublishCommandTest(unittest.TestCase):

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name
        for name, value in (("need_cec_ctl", "cec-ctl"), ("open_tap", "/dev/cec1")):
            patcher = mock.patch.object(cec_tap, name, return_value=value)
            patcher.start()
            self.addCleanup(patcher.stop)
        patcher = mock.patch("sys.stderr")
        patcher.start()
        self.addCleanup(patcher.stop)

    def run_publish(self, *extra):
        path = _write_config(self.dir, GOOD, 0o600)
        return cec_tap.main(["publish", "--config", str(path), *extra])

    def test_missing_config_is_exit_3(self):
        absent = Path(self.dir) / "absent.env"
        self.assertEqual(
            cec_tap.main(["publish", "--config", str(absent)]), cec_tap.EXIT_MISSING
        )

    def test_unsafe_config_is_exit_3(self):
        path = _write_config(self.dir, GOOD, 0o644)
        self.assertEqual(
            cec_tap.main(["publish", "--config", str(path)]), cec_tap.EXIT_MISSING
        )

    def test_missing_paho_is_exit_3(self):
        with mock.patch.dict(sys.modules, {"paho": None, "paho.mqtt": None}):
            self.assertEqual(self.run_publish(), cec_tap.EXIT_MISSING)

    def test_needs_root_comes_first(self):
        with mock.patch.object(os, "geteuid", return_value=1000):
            cec_tap.open_tap.side_effect = cec_tap.TapError(
                "needs root", cec_tap.EXIT_NEEDS_ROOT
            )
            self.assertEqual(self.run_publish(), cec_tap.EXIT_NEEDS_ROOT)

    def test_default_config_path_is_the_documented_one(self):
        self.assertEqual(cec_tap.MQTT_CONFIG, Path("/etc/cec-tap/mqtt.env"))


class CommandLineTest(unittest.TestCase):

    def test_needs_root(self):
        with mock.patch.object(os, "geteuid", return_value=1000):
            with mock.patch.object(cec_tap, "need_cec_ctl"):
                self.assertEqual(cec_tap.main(["watch"]), cec_tap.EXIT_NEEDS_ROOT)

    def test_decode_missing_file(self):
        self.assertEqual(cec_tap.main(["decode", "/nonexistent"]), cec_tap.EXIT_USAGE)


if __name__ == "__main__":
    unittest.main()
