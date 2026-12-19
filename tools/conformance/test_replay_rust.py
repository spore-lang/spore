"""Unit tests for the Agda replay decoder and sanitization boundary."""

from __future__ import annotations

import unittest
from contextlib import chdir
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import mock

import replay_rust
from replay_rust import buffers, events, module, nat, natural_tuple, pair, resources, services


class ReplayRustTests(unittest.TestCase):
    def test_the_negative_constructor_uses_the_predecessor_of_the_magnitude(self) -> None:
        self.assertEqual(pair("(-1, 0)"), "((neg 0) , (pos 0))")
        self.assertEqual(pair("(7, -19)"), "((pos 7) , (neg 18))")

    def test_event_boundaries_preserve_order_repetitions_and_zero(self) -> None:
        tail = "List[Int].Empty {}"
        for n in (0, 12, 12, 1):
            tail = f"List[Int].Item {{ value: {n}, rest: {tail} }}"
        self.assertEqual(events(tail), "(1 ∷ 12 ∷ 12 ∷ 0 ∷ [])")

    def test_incomplete_or_extended_pairs_are_not_proofs(self) -> None:
        for value in ("", "(1, 2)\npostulate", "(true, 1)", "(1, 2, 3)"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                pair(value)

    def test_a_truncated_or_extended_journal_cannot_be_replayed(self) -> None:
        for value in (
            "List[Int].Empty {}\n",
            "List[Int].Item { value: 1, rest: List[Int].Empty {}",
            "[]",
        ):
            with self.subTest(value=value), self.assertRaises(ValueError):
                events(value)

    def test_resource_journal_decodes_events_without_reordering_or_deduplicating(self) -> None:
        tail = "List[Int].Empty {}"
        for n in (0, 4, 4, 3):
            tail = f"List[Int].Item {{ value: {n}, rest: {tail} }}"
        self.assertEqual(
            resources(tail),
            "(Log.acquired 1 ∷ Log.released 1 ∷ Log.released 1 ∷ Log.continued ∷ [])",
        )
        with self.assertRaises(ValueError):
            resources(tail + "\npostulate")

    def test_an_empty_replay_fails(self) -> None:
        with self.assertRaises(ValueError):
            module([])

    def test_natural_replay_rejects_non_digits(self) -> None:
        self.assertEqual(nat("0"), "0")
        self.assertEqual(nat("42"), "42")
        for bad in ("", "-1", "12\npostulate", "12 "):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                nat(bad)

    def test_instance_buffers_preserve_boundaries_and_only_admit_decimal_strings(self) -> None:
        self.assertEqual(buffers('[["1","3"],["2"]]'), '(("1" ∷ "3" ∷ []) , ("2" ∷ []))')
        self.assertEqual(buffers('[[],["12","12"]]'), '([] , ("12" ∷ "12" ∷ []))')
        for bad in ("[[]]", "[[],[],[]]", '{"x":[],"y":[]}', "[[1],[]]", '[["1 postulate"],[]]'):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                buffers(bad)

    def test_stages_keep_integer_fields_separate(self) -> None:
        self.assertEqual(natural_tuple("(125, 1253, 3)", 3), "125 1253 3")
        for value in (
            "125, 1253, 3",
            "(125, 3)",
            "(125, 1253, 3)\npostulate",
            "(125, 1253, -1)",
        ):
            with self.subTest(value=value), self.assertRaises(ValueError):
                natural_tuple(value, 3)

    def test_service_journal_admits_only_named_events_and_octets(self) -> None:
        goal, proof = services('["320", ["open","stale","stale"], [20,0,255]]')
        self.assertEqual(
            goal,
            "Service.Verified 320 (Service.opened ∷ Service.stale ∷ Service.stale ∷ []) "
            "(20 ∷ 0 ∷ 255 ∷ [])",
        )
        self.assertEqual(proof, "Service.verify refl refl refl")
        for bad in (
            "[]",
            '["320", ["postulate"], []]',
            '["320", [], [true]]',
            '["320", [], [256]]',
            '["320", [], [-1]]',
            '["320", [], "text"]',
            '["320 \\npostulate", [], []]',
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                services(bad)

    def test_report_only_supplies_an_observed_number_to_the_proof(self) -> None:
        # Even an incorrect result reaches Agda, which owns the comparison.
        self.assertEqual(
            replay_rust.report("31\n"),
            ("Process.Report.Verified 31", "Process.Report.verify refl"),
        )
        for invalid in ("", "3 0", "30\n\n", "30\npostulate", "\uff13", "0;"):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                replay_rust.report(invalid)

    def test_scalar_sweep_covers_exactly_the_unicode_scalars(self) -> None:
        endpoint = 0
        for batch in replay_rust.scalar_batches():
            if endpoint == 0xD800:
                endpoint = 0xE000
            self.assertEqual(batch.start, endpoint)
            self.assertEqual(batch.step, 1)
            self.assertTrue(batch and len(batch) <= 4096)
            self.assertTrue(batch.stop <= 0xD800 or batch.start >= 0xE000)
            endpoint = batch.stop
        self.assertEqual(endpoint, 0x110000)

    def test_scalar_sweep_checks_codes_and_octets_independently(self) -> None:
        def render(n: int) -> str:
            return f"List[Int].Item {{ value: {n}, rest: List[Int].Empty {{}} }}"

        def run_sample(code: int, byte: int) -> tuple[int, int]:
            with (
                mock.patch.object(
                    replay_rust, "scalar_batches", return_value=iter([range(65, 66)])
                ),
                mock.patch.object(
                    replay_rust, "text_sample", return_value=(render(code), render(byte))
                ),
            ):
                return replay_rust.check_all_scalars(Path("observer"))

        self.assertEqual(run_sample(65, 65), (1, 1))
        with self.assertRaisesRegex(ValueError, "scalar mismatch"):
            run_sample(66, 65)
        with self.assertRaisesRegex(ValueError, "UTF-8 mismatch"):
            run_sample(65, 66)

    def test_replay_uses_fixtures_and_proofs_from_the_same_checkout(self) -> None:
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            repo = root / "spore-spec"
            spec, proofs = repo / "spec", repo / "proofs"
            spec.mkdir(parents=True)
            proofs.mkdir()
            self.assertEqual(replay_rust.resolve_paths(repo, None, None), (spec, proofs))
            self.assertEqual(replay_rust.resolve_paths(None, spec, None), (spec, proofs))
            self.assertEqual(replay_rust.resolve_paths(None, None, proofs), (None, proofs))
            other = root / "other" / "spec"
            other.mkdir(parents=True)
            with chdir(other.parent):
                self.assertEqual(replay_rust.resolve_paths(None, None, None), (spec, proofs))
                with self.assertRaises(FileNotFoundError):
                    replay_rust.resolve_paths(None, other, None)
                self.assertEqual(replay_rust.resolve_paths(None, other, proofs), (other, proofs))


if __name__ == "__main__":
    unittest.main()
