# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Tests for compare_taps.py."""

import contextlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).parent))
import compare_taps  # pylint: disable=wrong-import-position


def line(data, ack=True, complete=True, time=None):
    return json.dumps({"ack": ack, "bytes": data, "complete": complete, "time": time})


class CompareTapsTest(unittest.TestCase):

    def run_tool(self, board, pi, *options):
        with tempfile.TemporaryDirectory() as folder:
            paths = []
            for name, lines in (("board", board), ("pi", pi)):
                path = Path(folder, name)
                path.write_text("\n".join(lines), encoding="utf-8")
                paths.append(str(path))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                status = compare_taps.main([*paths, "--least", "3", *options])
        return status, out.getvalue()

    BUS = [line(f"04:{n:02x}") for n in range(10)]

    def test_different_start_and_stop_still_pass(self):
        status, text = self.run_tool(self.BUS[2:], self.BUS[:8])
        self.assertEqual(status, 0, text)
        self.assertIn("in order: 6 ", text)

    def test_status_lines_cut_lines_times_and_broken_frames_do_not_count(self):
        board = ['ack":true}', "# up", *self.BUS, line("04", complete=False), '{"a']
        pi = [line(f"04:{n:02x}", time="2026-01-01T00:00:00.000Z") for n in range(10)]
        status, text = self.run_tool(board, pi)
        self.assertEqual(status, 0, text)
        self.assertIn("broke off: 1 on the board, 0 on the Pi", text)

    def test_a_missing_frame_fails_and_is_shown_only_on_request(self):
        board = self.BUS[:4] + self.BUS[5:]
        status, text = self.run_tool(board, self.BUS)
        self.assertEqual(status, 1)
        self.assertIn("only on the Pi: 1", text)
        self.assertNotIn("04:04", text)
        self.assertIn("04:04", self.run_tool(board, self.BUS, "--show")[1])

    def test_a_different_acknowledgment_fails(self):
        board = self.BUS[:4] + [line("04:04", ack=False)] + self.BUS[5:]
        self.assertEqual(self.run_tool(board, self.BUS)[0], 1)

    def test_frames_out_of_order_fail(self):
        board = self.BUS[:4] + [self.BUS[5], self.BUS[4]] + self.BUS[6:]
        self.assertEqual(self.run_tool(board, self.BUS)[0], 1)

    def test_a_tap_that_went_deaf_fails(self):
        status, text = self.run_tool(self.BUS[:5], self.BUS)
        self.assertEqual(status, 1)
        self.assertIn("stopped hearing", text)

    def test_too_little_to_judge_fails(self):
        self.assertEqual(self.run_tool(self.BUS[:2], self.BUS[:2])[0], 1)
        self.assertEqual(self.run_tool([], [])[0], 1)


if __name__ == "__main__":
    unittest.main()
