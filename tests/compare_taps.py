#!/usr/bin/python3
# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Compares what two taps on the same bus heard at the same time.

  tests/compare_taps.py board.log pi.jsonl

Each file holds one JSON object a line, as `cec-tap publish` or the board sends
them; other lines are skipped, so a log of the board's USB port will do. The
taps never start and stop together, so only the stretch both heard counts: from
the first complete frame they share to the last. Passes when every complete
frame there is the same in bytes, acknowledgment and order.

Prints counts only, since a real bus is private; --show also prints the frames
that differ.
"""

import argparse
import json
from pathlib import Path
import sys

from compare_decoders import in_order

# Less shared than this, and one tap was started late or went deaf.
LEAST_SHARED = 0.7


def heard(text: str) -> tuple[list[dict], int]:
    """The complete frames in a log, and how many broke off."""
    frames = []
    for line in text.splitlines():
        if line.startswith("{"):
            try:
                frames.append(json.loads(line))
            except json.JSONDecodeError:
                continue  # The log began or ended in the middle of a line.
    complete = [{"bytes": f["bytes"], "ack": f["ack"]} for f in frames if f["complete"]]
    return complete, len(frames) - len(complete)


def differences(a: list[dict], b: list[dict]) -> tuple[int, list[dict], list[dict]]:
    """The shared frames' count, and what only one tap heard between them."""
    pairs = in_order(a, b)
    if not pairs:
        return 0, a, b
    only = []
    for side, frames in enumerate((a, b)):
        shared = {pair[side] for pair in pairs}
        first, last = pairs[0][side], pairs[-1][side]
        only.append([frames[i] for i in range(first, last) if i not in shared])
    return len(pairs), only[0], only[1]


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("board", type=Path)
    parser.add_argument("pi", type=Path)
    parser.add_argument(
        "--least",
        type=int,
        default=100,
        help="shared frames needed for a pass (default %(default)s)",
    )
    parser.add_argument(
        "--show", action="store_true", help="print the frames that differ"
    )
    args = parser.parse_args(argv)
    texts = []
    for path in (args.board, args.pi):
        try:
            texts.append(path.read_text(encoding="utf-8", errors="replace"))
        except OSError as error:
            parser.error(f"cannot read {path}: {error.strerror}")

    (board, board_broken), (pi, pi_broken) = (heard(text) for text in texts)
    shared, board_only, pi_only = differences(board, pi)
    print(f"the same on both, in order: {shared} complete frames")
    print(f"only on the board: {len(board_only)}; only on the Pi: {len(pi_only)}")
    print(f"broke off: {board_broken} on the board, {pi_broken} on the Pi")
    if args.show:
        for label, frames in (("board only", board_only), ("Pi only", pi_only)):
            for frame in frames:
                print(label, json.dumps(frame, sort_keys=True))
    if shared < args.least:
        print(f"FAIL: too few to judge; at least {args.least} are needed")
        return 1
    if shared < LEAST_SHARED * max(len(board), len(pi)):
        print(f"FAIL: of {len(board)} frames on the board and {len(pi)} on the Pi,")
        print("too few are shared: one started late, or stopped hearing the bus")
        return 1
    passed = not board_only and not pi_only
    print("PASS" if passed else "FAIL: the taps differ")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
