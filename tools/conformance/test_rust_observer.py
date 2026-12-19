"""Black-box requests, partial replies, and the spore-spec verdict boundary."""

from __future__ import annotations

import unittest
from dataclasses import replace
from importlib.util import find_spec
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from rust_observer import observe, request, resolve_output_path, run

HAS_SPEC = find_spec("spore_spec") is not None
if HAS_SPEC:
    from spore_spec.catalog import digest_files
    from spore_spec.conformance.verdict import judge
    from spore_spec.models import Binding, CaseSpec, Implementation


class ObserverIOTests(unittest.TestCase):
    def test_malformed_binding_maps_are_reported_as_observer_failures(self) -> None:
        with patch("subprocess.run") as process:
            process.return_value.stdout = '{"parse": true, "ok": true, "types": null}'
            self.assertIn("crash", run(Path("observe"), {}))

    def test_output_path_stays_within_base_directory(self) -> None:
        with TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            for path in (Path(".artifacts/obs.json"), base / "obs.json"):
                self.assertEqual(resolve_output_path(path, base), base / path)
            for escaped in (Path("../outside.json"), base.parent / "outside.json"):
                with self.subTest(escaped=escaped), self.assertRaises(ValueError):
                    resolve_output_path(escaped, base)


@unittest.skipUnless(HAS_SPEC, "run in the spore-spec Python environment")
class ObserverTests(unittest.TestCase):
    def setUp(self) -> None:
        source = Path(self.enterContext(TemporaryDirectory())) / "expr.sp"
        source.write_bytes(b"static x = 2;\r\n")
        self.case = CaseSpec("expr", "dynamic/ok", (source,), bindings=(Binding("x", "Int", "2"),))
        self.impl = Implementation("test", "1")

    def verdicts(self, case, reply):
        rows = observe(case, "grammar", self.impl, "build", reply)
        for obs, record in rows:
            self.assertEqual(obs.claim_kind, record["claim"]["kind"])
            self.assertEqual(obs.binding_name, record["claim"].get("binding"))
            self.assertNotIn("expect", record["claim"])
        return [judge(case, obs, self.impl).status for obs, _ in rows]

    def test_only_the_judge_sees_expected_types_and_values(self) -> None:
        wrong = replace(self.case, id="other", bindings=(Binding("x", "Bool", "false"),))
        self.assertEqual(request(self.case), request(wrong))
        self.assertEqual(
            request(self.case),
            {"source": "static x = 2;\r\n", "bindings": ["x"], "stage": "dynamic"},
        )
        reply = {"parse": True, "ok": True, "types": {"x": "Int"}, "values": {"x": "2"}}
        self.assertEqual(self.verdicts(self.case, reply), ["pass"] * 3)
        self.assertEqual(self.verdicts(wrong, reply), ["pass", "fail", "fail"])
        for _, record in observe(self.case, "grammar", self.impl, "build", reply):
            self.assertEqual(record["subject"]["source_sha256"], digest_files(self.case.sources))

    def test_missing_results_and_runtime_errors_cannot_pass(self) -> None:
        ok = {"parse": True, "ok": True}
        for reply, expected in [
            ({"crash": "timeout"}, ["fail"] * 3),
            ({"parse": False}, ["fail", "uncovered", "uncovered"]),
            ({"parse": True, "ok": False}, ["pass", "fail", "uncovered"]),
            (ok, ["pass", "uncovered", "uncovered"]),
            ({**ok, "values": {"x": "2"}}, ["pass", "uncovered", "pass"]),
            (
                {**ok, "types": {"x": "Int"}, "values": {"x": "2"}, "errors": {"x": "abort"}},
                ["pass", "pass", "fail"],
            ),
        ]:
            with self.subTest(reply=reply):
                self.assertEqual(self.verdicts(self.case, reply), expected)

    def test_missing_static_type_is_not_an_acceptance(self) -> None:
        case = replace(self.case, stop="static/accept", bindings=(Binding("x", "Int"),))
        for types, status in [({}, "uncovered"), ({"x": "Bool"}, "fail"), ({"x": "Int"}, "pass")]:
            reply = {"parse": True, "ok": True, "types": types}
            self.assertEqual(self.verdicts(case, reply), ["pass", status])

    def test_package_context_not_case_id_selects_the_module(self) -> None:
        case = replace(self.case, stop="static/reject", bindings=())
        for key in ("standard_module", "user_module"):
            configured = replace(case, context=((key, "builtin"),))
            self.assertEqual(request(configured), {**request(case), key: "builtin"})
            self.assertEqual(self.verdicts(configured, {"parse": False}), ["fail", "uncovered"])

    def test_structure_requires_both_sources_to_parse(self) -> None:
        second = self.case.sources[0].with_name("other.sp")
        second.write_bytes(b"static x = 3;")
        case = CaseSpec("pair", "syntax/structure", (*self.case.sources, second), same=False)
        self.assertEqual(request(case)["other"], "static x = 3;")
        self.assertEqual(self.verdicts(case, {"parse": True, "same": False}), ["pass"])
        self.assertEqual(self.verdicts(case, {"parse": False, "same": False}), ["fail"])
