# SPDX-FileCopyrightText: 2026 Curtis Galloway
# SPDX-License-Identifier: Apache-2.0
"""Tests for the parts of build.py that need no image."""

import argparse
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import build  # pylint: disable=wrong-import-position


class PublicKeyTest(unittest.TestCase):
    """What --agent-key accepts."""

    def read(self, text: str) -> str:
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "key"
            path.write_text(text)
            return build.public_key(str(path))

    def test_reads_one_key(self):
        self.assertEqual(
            self.read("ssh-ed25519 AAAA agent\n"), "ssh-ed25519 AAAA agent"
        )

    def test_refuses_anything_else(self):
        private = "-----BEGIN OPENSSH PRIVATE KEY-----\nsecret\n"
        for text in ("", private, "ssh-ed25519 AAAA a\nssh-ed25519 BBBB b\n"):
            with self.assertRaises(argparse.ArgumentTypeError) as caught:
                self.read(text)
            self.assertNotIn("secret", str(caught.exception))

    def test_reports_a_missing_file(self):
        with self.assertRaises(argparse.ArgumentTypeError):
            build.public_key("/no/such/key.pub")


if __name__ == "__main__":
    unittest.main()
