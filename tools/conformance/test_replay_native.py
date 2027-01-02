"""Inputs shared by the checker, native driver and Agda reader."""

import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from replay_native import INDEXED_CLIENT, caller, snapshot, swap_both
from replay_sources import single


class NativeInputTests(unittest.TestCase):
    def test_one_snapshot_per_guard_with_the_exact_source_prefix(self) -> None:
        raw = b"fn fold() -> Int { 1 }\r\n"
        reader, comparison = single(raw)
        entries = {}
        for guard in (None, True, False):
            with TemporaryDirectory() as folder:
                root = Path(folder)
                snapshot(root, raw, caller(guard))
                self.assertEqual((root / "input.sp").read_bytes(), raw)
                self.assertEqual((root / "SourceFolds.agda").read_bytes(), reader.encode())
                self.assertEqual((root / "ObservedSources.agda").read_bytes(), comparison.encode())
                app = (root / "main.sp").read_bytes()
                self.assertTrue(app.startswith(raw))
                entries[guard] = app[len(raw):]
        self.assertNotIn(b"match fold[", entries[None])
        self.assertIn(b"match fold[", entries[True])
        self.assertIn(b"true,", entries[True])
        self.assertEqual(entries[False], entries[True].replace(b"true,", b"false,"))

    def test_negative_control_changes_only_the_first_call(self) -> None:
        left = b"f(join, alt, k);"
        right = b"f(join, k, alt);"
        self.assertEqual(swap_both(left + right), right + right)
        for raw in (left, right + right, right + left):
            with self.assertRaises(ValueError):
                swap_both(raw)

    def test_caller_does_not_replace_an_existing_program(self) -> None:
        with TemporaryDirectory() as folder:
            root = Path(folder)
            target = root / "main.sp"
            target.write_bytes(b"leave unchanged")
            with self.assertRaises(FileExistsError):
                snapshot(root, b"input", INDEXED_CLIENT)
            self.assertEqual(target.read_bytes(), b"leave unchanged")
