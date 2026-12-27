#!/usr/bin/python3
# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Makes the expected output for the Rust decoder's tests, using cec-ctl.

  tests/reference.py corpus            invented frames, one JSON object a line
  tests/reference.py sample            cec-ctl's own text for an invented session
  tests/reference.py expected x.pin    the frames cec-tap finds in a trace

Runs where cec-ctl does (the build VM). Output is what `cec-tap publish` would
send, without "time". The corpus and the sample hold invented messages only: this
repository is public, so nothing decoded from a real bus belongs in it.
"""

import json
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).parent))
from test_cec_tap import cec_tap  # pylint: disable=wrong-import-position

HEADER = """# cec-ctl --store-pin
# version 2
# start_monotonic 10.000000000
# start_timeofday 1700000000.000000
# log_addr_mask 0x0000
# phys_addr f.f.f.f
10.000000000 0x10 0xffff 0x0000
10.000100000 0x1
"""
GAP_US = 50_000
VENDORS = """000039 0000f0 0005cd 000678 000982 0009b0 000cb8 000ce7 0010fa 001582
001950 001a11 0020c7 002467 008045 00903e 009053 00a0de 00d0d5 00e036 00e091
08001f 080046 18c086 534850 6b746d 8065e9 9c645e 123456""".split()


class Trace:
    """Writes CEC frames as a .pin trace with nominal timing."""

    def __init__(self):
        self.now = 11_000_000
        self.lines = [HEADER]

    def _level(self, level: int) -> None:
        self.lines.append(f"{self.now / 1e6:.9f} 0x{level}\n")

    def _pulse(self, low: int, total: int) -> None:
        self._level(0)
        self.now += low
        self._level(1)
        self.now += total - low

    def frame(self, data: bytes, ack: bool = True, whole: bool = True) -> None:
        """Adds a frame; one that is not whole stops before its last byte."""
        # An ACK is a 0, except on a broadcast, where a 0 refuses the message.
        broadcast = data[0] & 0xF == 0xF
        ack_bit = int(ack == broadcast)
        self._pulse(3700, 4500)
        for i, byte in enumerate(data):
            bits = [byte >> n & 1 for n in range(7, -1, -1)]
            for bit in bits + [int(whole and i == len(data) - 1), ack_bit]:
                self._pulse(600 if bit else 1500, 2400)
        self._level(1)
        self.now += GAP_US

    def text(self) -> str:
        return "".join(self.lines)


def corpus_frames() -> list[tuple[bytes, bool]]:
    """Every opcode and address, and every value of each decoded field."""
    frames = [bytes([a << 4 | b]) for a in range(16) for b in (a, 15 - a)]
    frames += [bytes([0x40, op]) for op in range(256)]
    frames += [bytes([0x4F, op, 1, 2, 3, 4]) for op in range(256)]
    frames += [bytes([0x04, 0x44, v]) for v in range(256)]
    for op in (0x72, 0x7E, 0x8E, 0x90, 0x9E):
        frames += [bytes([0x40, op, v]) for v in (*range(10), 0x7F, 0xFF)]
    for op in (0x70, 0x82):
        frames += [bytes([0x4F, op, *pa]) for pa in ((0, 0), (0x12, 0x34), (255, 255))]
    frames += [bytes([0x4F, 0x84, 0x31, 0, v]) for v in (*range(10), 0xFF)]
    frames += [b"\x4f\x87" + bytes.fromhex(v) for v in VENDORS]
    frames += [b"\x40\xa0" + bytes.fromhex(v) + b"\x01\xab" for v in VENDORS]
    frames += [b"\x40\x89" + bytes(range(n)) for n in range(15)]
    names = (b"", b"A", b"Den TV", b"x" * 14, b'q"\\', b"a\x00b", b"\xc3\xa9\x07")
    frames += [b"\x40\x47" + name for name in names]
    flags = [0, 0x7F, 0xFF, *(1 << n for n in range(8)), *range(0x40, 0x60)]
    for v in flags:
        frames.append(bytes([0x4F, 0xA6, 6, v, 0x02, 0x00]))
        frames.append(bytes([0x4F, 0xA6, 5, 0x10, 0x0A, v & 0x7F]))
        frames.append(bytes([0x4F, 0xA6, 6, 0x10, v & 0x7F, 0x10]))
        frames.append(bytes([0x4F, 0xA6, 6, 0x10, 0x80 | v, 0x01, 0x90, 0x02]))
    result = [(f, True) for f in frames]
    result += [(f, False) for f in (b"\x44", b"\x40\x8f", b"\x4f\x36", b"\x4f")]
    return list(dict.fromkeys(result))


def sample_text() -> str:
    """A short made-up session: polls, requests, replies and two broken frames."""
    trace = Trace()
    trace.frame(b"\x00", ack=False)
    trace.frame(b"\x0f", whole=False)
    trace.frame(b"\x0f\x84", whole=False)
    trace.frame(b"\x0f\x84\x00\x00\x00")
    trace.frame(b"\x40")
    trace.frame(b"\x40\x83")
    trace.frame(b"\x4f\x84\x31\x00\x04")
    trace.frame(b"\x04\x46")
    trace.frame(b"\x40\x47Example")
    trace.frame(b"\x50\xa0\x00\x15\x82\x01\x02\x03")
    trace.frame(b"\x4f\x82\x31\x00")
    trace.frame(b"\x04\x44\x41")
    trace.frame(b"\x04\x45")
    trace.frame(b"\x0f\x36")
    return analyze(trace.text())


def analyze(text: str) -> str:
    """What cec-ctl prints for a trace."""
    return subprocess.run(
        ["cec-ctl", "--analyze-pin", "-"],
        input=text.encode("ascii"),
        stdout=subprocess.PIPE,
        check=True,
    ).stdout.decode("utf-8", "replace")


def expected(text: str) -> list[dict]:
    """The frames cec-tap makes of a trace."""
    filtered, _ = cec_tap.deglitch(text)
    analyzed = analyze(filtered)
    frames = []
    parser = cec_tap.FrameParser(frames.append)
    for line in analyzed.split("\n"):
        parser.feed(line)
    parser.flush()
    result = [json.loads(frame.to_json()) for frame in frames]
    for frame in result:
        del frame["time"]
    return result


def main(argv: list[str]) -> int:
    if argv == ["corpus"]:
        frames = corpus_frames()
        trace = Trace()
        for data, ack in frames:
            trace.frame(data, ack)
        found = expected(trace.text())
        sent = [(data.hex(":"), ack) for data, ack in frames]
        if [(f["bytes"], f["ack"]) for f in found] != sent:
            sys.exit("reference.py: cec-ctl did not decode every frame as sent")
    elif argv == ["sample"]:
        sys.stdout.write(sample_text())
        return 0
    elif len(argv) == 2 and argv[0] == "expected":
        found = expected(Path(argv[1]).read_text(encoding="ascii"))
    else:
        print(__doc__, file=sys.stderr)
        return 2
    for frame in found:
        print(json.dumps(frame, sort_keys=True, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
