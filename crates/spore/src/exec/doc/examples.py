"""Read selected cases and judge evidence in an explicitly trusted spore-spec checkout."""

import json
import sys
from pathlib import Path


def export(repo: Path, ids: set[str]) -> dict:
    sys.path.insert(0, str(repo.resolve(strict=True) / "src"))
    from spore_spec.catalog import load_cases, relative_source
    from spore_spec.conformance.evidence import (
        iter_evidence_verdicts,
        list_evidence_files,
    )
    from spore_spec.models import CaseLoadError

    try:
        cases = load_cases()
        linked = {case.id: case for case in cases if case.id in ids}
        verdicts = iter_evidence_verdicts(list_evidence_files(), cases=cases)
        credits = credits_for(linked, verdicts)
    except CaseLoadError as error:
        raise ValueError(str(error)) from error
    programs = {}
    for key, case in linked.items():
        path = case.sources[0]
        programs[key] = {
            "file": relative_source(path),
            "source": path.read_bytes().decode(),
            "stop": case.stop,
            "rules": case.rules,
            "bindings": {
                b.name: {"type": b.type_name, "value": b.value} for b in case.bindings
            },
        }
    return {"cases": programs, "credits": credits}


def credits_for(linked, verdicts) -> dict[str, list[str]]:
    credits: dict[str, list[str]] = {}
    for verdict in verdicts:
        case = linked.get(verdict.case_id)
        if not case:
            continue
        if verdict.status == "fail":
            raise ValueError(f"{case.id}: conflicting evidence: {verdict.detail}")
        obs = verdict.observation
        if verdict.status != "pass" or not obs or verdict.layer != case.layer:
            continue
        key = case.id
        if case.bindings:
            # A passing verdict can omit the binding only for a single-binding case.
            key += f"#{obs.binding_name or case.bindings[0].name}"
        checker = f"{obs.checker_name}@{obs.checker_revision}"
        if checker not in credits.setdefault(key, []):
            credits[key].append(checker)
    return credits


if __name__ == "__main__":
    try:
        json.dump(
            export(Path(sys.argv[1]), set(json.load(sys.stdin.buffer))), sys.stdout
        )
    except (OSError, ValueError, ImportError, SyntaxError) as error:
        sys.exit(f"cannot load documentation examples: {error}")
