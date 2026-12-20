"""The manual credits only the exact claims accepted by spore-spec."""

import runpy
import unittest
from dataclasses import replace
from importlib.util import find_spec
from pathlib import Path

HAS_SPEC = find_spec("spore_spec") is not None
if HAS_SPEC:
    from spore_spec.conformance.verdict import judge
    from spore_spec.models import Binding, CaseSpec, Implementation, Observation

    adapter = Path(__file__).parents[2] / "crates/spore/src/exec/doc/examples.py"
    credits_for = runpy.run_path(str(adapter))["credits_for"]


@unittest.skipUnless(HAS_SPEC, "run in the spore-spec Python environment")
class DocumentationEvidenceTests(unittest.TestCase):
    def test_credit_follows_the_judged_claim_not_a_legacy_result_field(self) -> None:
        bindings = (Binding("x", value="1"), Binding("y", value="2"))
        case = CaseSpec("pair", "dynamic/ok", (), bindings=bindings)
        checker = Implementation("test", "1")
        claim = Observation(
            "pair",
            "dynamic",
            "ok",
            {"binding": "x", "value": "2"},
            "source",
            "grammar",
            "test",
            "v1",
            binding="y",
        )
        passed = judge(case, claim, checker)
        syntax = judge(
            case, replace(claim, layer="syntax", observed={}, binding=None), checker
        )
        unknown = judge(case, replace(claim, status="unknown", binding="x"), checker)
        self.assertEqual(
            credits_for({case.id: case}, [syntax, unknown, passed, passed]),
            {"pair#y": ["test@v1"]},
        )
        conflict = judge(case, replace(claim, binding="x"), checker)
        with self.assertRaises(ValueError):
            credits_for({case.id: case}, [passed, conflict])
