#!/usr/bin/python3
# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Compares the Rust decoder with cec-ctl on one trace.

  tests/reference.py expected x.pin > x.jsonl     where cec-ctl runs
  tests/compare_decoders.py x.pin x.jsonl         where cargo runs

Passes when every complete frame cec-ctl finds appears in cec-decode-cli's
output, in order, with every key but "time" equal. Prints counts only, since a
real capture is private; --show also prints the frames that differ.
"""

import argparse
import json
from pathlib import Path
import subprocess
import sys

MANIFEST = Path(__file__).resolve().parent.parent / "firmware/Cargo.toml"


def frames_in(text: str) -> list[dict]:
    """The frames in JSON lines, without their times."""
    frames = [json.loads(line) for line in text.splitlines() if line]
    for frame in frames:
        frame.pop("time", None)
    return frames


def decode(trace: Path) -> list[dict]:
    """The frames cec-decode-cli finds."""
    command = ["cargo", "run", "--quiet", "--release"]
    command += ["--manifest-path", str(MANIFEST), "--package", "cec-decode-cli"]
    result = subprocess.run(
        command + ["--", str(trace.resolve())],
        stdout=subprocess.PIPE,
        encoding="utf-8",
        check=True,
    )
    return frames_in(result.stdout)


def in_order(wanted: list[dict], found: list[dict]) -> list[tuple[int, int]]:
    """Pairs the most frames that match in order (a longest common subsequence)."""
    best = [[0] * (len(found) + 1) for _ in range(len(wanted) + 1)]
    for i in reversed(range(len(wanted))):
        for j in reversed(range(len(found))):
            if wanted[i] == found[j]:
                best[i][j] = best[i + 1][j + 1] + 1
            else:
                best[i][j] = max(best[i + 1][j], best[i][j + 1])
    pairs = []
    i = j = 0
    while i < len(wanted) and j < len(found):
        if wanted[i] == found[j]:
            pairs.append((i, j))
            i, j = i + 1, j + 1
        elif best[i + 1][j] >= best[i][j + 1]:
            i += 1
        else:
            j += 1
    return pairs


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("trace", type=Path)
    parser.add_argument("expected", type=Path, help="from tests/reference.py")
    parser.add_argument(
        "--show", action="store_true", help="print the frames that differ"
    )
    args = parser.parse_args(argv)
    if not args.trace.is_file():
        print("skipped: there is no such trace")
        return 0
    if not args.expected.is_file():
        parser.error(f"no such file: {args.expected}")

    reference = frames_in(args.expected.read_text(encoding="utf-8"))
    wanted = [frame for frame in reference if frame["complete"]]
    found = decode(args.trace)
    complete = [frame for frame in found if frame["complete"]]
    pairs = in_order(wanted, complete)
    matched_wanted = {i for i, _ in pairs}
    matched_found = {j for _, j in pairs}
    missing = [f for i, f in enumerate(wanted) if i not in matched_wanted]
    extra = [f for j, f in enumerate(complete) if j not in matched_found]

    print(f"matched in order: {len(pairs)} of {len(wanted)} complete frames")
    print(f"extra complete frames from cec-decode: {len(extra)}")
    print(
        f"incomplete frames: {len(found) - len(complete)} from cec-decode, "
        f"{len(reference) - len(wanted)} from cec-ctl"
    )
    if args.show:
        for label, frames in (("missing", missing), ("extra", extra)):
            for frame in frames:
                print(label, json.dumps(frame, sort_keys=True))
    return 0 if len(pairs) == len(wanted) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
