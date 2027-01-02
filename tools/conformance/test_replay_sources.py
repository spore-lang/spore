"""Boundary between files on disk and the Agda source reader."""

from __future__ import annotations

import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from replay_sources import literal, modules, single


class FoldTests(unittest.TestCase):
    def test_text_is_not_normalized_or_interpreted_as_agda(self) -> None:
        self.assertEqual(literal(b"fn@<u>\r\n\tA \r B\n"), r'"fn@<u>\r\n\tA \r B\n"')
        for raw in (b"", b'"', b"\\n", b"\x00", b"\x80", b"{-# OPTIONS #-}"):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                literal(raw)

    def test_standalone_claim_takes_only_the_contents(self) -> None:
        claim, compare = single(b"first\r\n")
        self.assertIn(r'text = "first\r\n"', claim)
        self.assertIn("Check.Proven text", claim)
        self.assertNotIn("Observed", claim)
        self.assertIn("ObservedFold.Example", compare)
        self.assertIn("same = refl", compare)
        self.assertIn("Proof.Compared checkedRun", compare)
        other, same_proof = single(b"second")
        self.assertNotEqual(claim, other)
        self.assertEqual(compare, same_proof)

    def test_catalog_is_discovered_from_both_sets_of_source_files(self) -> None:
        with TemporaryDirectory() as temp:
            root = Path(temp)
            for verdict in ("accept", "reject"):
                (root / verdict).mkdir()
                for family in ("siblings", "result"):
                    path = root / verdict / f"recursive-{family}-example.sp"
                    path.write_bytes(b"fold")
            raw, replay = modules(root)
            self.assertEqual(raw.count('text = "fold"'), 4)
            self.assertNotIn("Observed", raw)
            self.assertEqual(replay.count("import ObservedProgram."), 4)
            self.assertIn("ObservedProgram.reject.recursive-result-example", replay)
            self.assertIn("ObservedProgram.accept.recursive-siblings-example", replay)
            path.rename(path.with_name("recursive-result-bad name.sp"))
            with self.assertRaisesRegex(ValueError, "invalid fold name"):
                modules(root)
            path.with_name("recursive-result-bad name.sp").unlink()
            with self.assertRaisesRegex(ValueError, "missing reject"):
                modules(root)
