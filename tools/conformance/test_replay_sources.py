"""Boundary between files on disk and the Agda source reader."""

from __future__ import annotations

import subprocess
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from replay_sources import literal, modules, single


def read_stream(output: Path, raw: bytes, *options: str) -> subprocess.CompletedProcess[bytes]:
    reader = Path(__file__).resolve().with_name("replay_sources.py")
    return subprocess.run(
        [sys.executable, "-I", "-B", str(reader), "--stdin", *options],
        cwd=output,
        input=raw,
        capture_output=True,
    )


class FoldTests(unittest.TestCase):
    def test_paired_reader_uses_one_binary_snapshot(self) -> None:
        raw = b"first\r\nsecond\tthird\r"
        with TemporaryDirectory() as temp:
            output = Path(temp)
            run = read_stream(output, raw, "--compare")
            self.assertEqual(run.returncode, 0, run.stderr)
            folds, replay = single(raw)
            self.assertEqual((output / "input.sp").read_bytes(), raw)
            self.assertEqual((output / "SourceFolds.agda").read_bytes(), folds.encode())
            self.assertEqual((output / "ObservedSources.agda").read_bytes(), replay.encode())

    def test_standalone_reader_never_replaces_a_file(self) -> None:
        with TemporaryDirectory() as temp:
            output = Path(temp)
            run = read_stream(output, b"first")
            self.assertEqual(run.returncode, 0, run.stderr)
            proof = output / "SourceFolds.agda"
            self.assertEqual(list(output.iterdir()), [proof])
            self.assertNotEqual(read_stream(output, b"second").returncode, 0)
            self.assertEqual(proof.read_bytes(), single(b"first")[0].encode())

    def test_invalid_stream_leaves_no_files(self) -> None:
        with TemporaryDirectory() as temp:
            output = Path(temp)
            self.assertNotEqual(read_stream(output, b"\\n", "--compare").returncode, 0)
            self.assertEqual(list(output.iterdir()), [])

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
