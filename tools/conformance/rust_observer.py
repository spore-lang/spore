"""Run the Rust observer against a local spore-spec checkout.

Only sources, package context, stopping layer and requested names reach the
compiler. The normal conformance verdicts from spore-spec own all comparisons.
This command never writes observations back into spore-spec.
"""

from __future__ import annotations

import argparse
import json
import subprocess
from collections import Counter
from pathlib import Path
from typing import TYPE_CHECKING, Any

if TYPE_CHECKING:
    from spore_spec.models import CaseSpec, Implementation, Observation, ObservationStatus


def resolve_spec_dir(path: Path) -> Path:
    resolved = path.resolve(strict=True)
    if (resolved / "rules.toml").is_file():
        return resolved
    nested = resolved / "spec"
    if (nested / "rules.toml").is_file():
        return nested
    raise FileNotFoundError(f"could not locate rules.toml under {resolved}")


def resolve_output_path(path: Path, base: Path | None = None) -> Path:
    root = (base or Path.cwd()).resolve()
    target = (root / path).resolve()
    if not target.is_relative_to(root):
        raise ValueError(f"output path must stay within {root}: {path}")
    return target


def request(case: CaseSpec) -> dict[str, object]:
    sources = [path.read_bytes().decode() for path in case.sources]
    result: dict[str, object] = {
        "stage": case.layer,
        "source": sources[0],
        "bindings": [b.name for b in case.bindings],
        **dict(case.context),
    }
    if len(sources) == 2:
        result["other"] = sources[1]
    return result


def run(binary: Path, payload: dict[str, object]) -> dict[str, Any]:
    try:
        completed = subprocess.run(
            [binary],
            input=json.dumps(payload) + "\n",
            capture_output=True,
            encoding="utf-8",
            check=True,
            timeout=30,
        )
        result = json.loads(completed.stdout)
        if (
            isinstance(result, dict)
            and type(result.get("parse")) is bool
            and all(isinstance(result.get(k, {}), dict) for k in ("types", "values", "errors"))
        ):
            return result
    except (subprocess.SubprocessError, ValueError) as error:
        return {"crash": str(error)}
    return {"crash": "invalid observer output"}


def result_for(
    claim: dict[str, Any], reply: dict[str, Any], impl: Implementation
) -> tuple[ObservationStatus, dict[str, object]]:
    if "crash" in reply:
        return "crashed", {}
    layer = claim["layer"]
    if layer == "syntax":
        if claim["kind"] == "structure":
            if reply["parse"] and type(reply.get("same")) is bool:
                return "ok", {"same": reply["same"]}
            return "rejected", {}
        accepted = reply["parse"]
        return ("ok" if accepted else "rejected"), {"accepted": accepted}
    if layer == "contract":
        return "ok", {"choice": impl.choices[claim["choice"]]}
    if not reply["parse"] or type(reply.get("ok")) is not bool:
        return "unknown", {}
    if layer == "static" and not reply["ok"]:
        return "rejected", {"accepted": False}
    if not reply["ok"]:
        return "unknown", {}
    if claim["kind"] == "accept":
        return "ok", {"accepted": True}
    name = claim["binding"]
    if layer == "static":
        typ = reply.get("types", {}).get(name)
        if isinstance(typ, str):
            return "ok", {"type": typ}
    elif name in reply.get("errors", {}):
        return "crashed", {"failure": reply["errors"][name]}
    elif isinstance(value := reply.get("values", {}).get(name), str):
        return "ok", {"value": value}
    return "unknown", {}


def observe(
    case: CaseSpec, grammar: str, impl: Implementation, revision: str, reply: dict[str, Any]
) -> list[tuple[Observation, dict[str, Any]]]:
    from spore_spec.catalog import claims_for, digest_files
    from spore_spec.models import Observation

    subject = {
        "case": case.id,
        "source_sha256": digest_files(case.sources),
        "grammar_sha256": grammar,
    }
    rows = []
    for claim in claims_for(case):
        status, observed = result_for(claim, reply, impl)
        observation = Observation(
            case.id,
            claim["layer"],
            status,
            observed,
            subject["source_sha256"],
            grammar,
            impl.name,
            revision,
            detail=reply.get("crash", reply.get("error", "")),
            kind=claim["kind"],
            binding=claim.get("binding"),
        )
        record = {
            "subject": subject,
            "claim": {k: v for k, v in claim.items() if k != "expect"},
            "result": {"status": status, "observed": observed},
            "checker": {"name": impl.name, "revision": revision},
        }
        rows.append((observation, record))
    return rows


def main() -> int:
    from spore_spec.catalog import grammar_digest, load_cases, load_rules
    from spore_spec.conformance.evidence import load_implementation
    from spore_spec.conformance.verdict import judge

    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument(
        "--spec",
        type=Path,
        default=Path("../spore-spec/spec"),
        help="path to a spore-spec checkout or its spec/ directory",
    )
    cli.add_argument("--observer", type=Path, required=True)
    cli.add_argument("--revision", required=True)
    cli.add_argument(
        "--output",
        type=Path,
        required=True,
        help="output JSON path (must stay within the current working directory)",
    )
    args = cli.parse_args()
    try:
        binary = args.observer.resolve(strict=True)
        root = resolve_spec_dir(args.spec)
        output_path = resolve_output_path(args.output)
    except (OSError, ValueError) as error:
        cli.error(str(error))
    impl = load_implementation("spore-next", Path(__file__).parent / "observers")
    grammar = grammar_digest(root / "grammar/spore.ohm")
    cases = load_cases(root / "conformance/cases", load_rules(root / "rules.toml"))
    if not cases:
        cli.error("no conformance cases found")
    records = []
    totals: Counter[tuple[str, str]] = Counter()
    for case in cases:
        reply = run(binary, request(case))
        for obs, record in observe(case, grammar, impl, args.revision, reply):
            records.append(record)
            verdict = judge(case, obs, impl)
            totals[obs.layer, verdict.status] += 1
            if verdict.status != "pass":
                print(case.id, obs.layer, verdict.status, verdict.detail or obs.detail)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_text(
        json.dumps({"observations": records}, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    print(len(cases), "cases,", len(records), "claims")
    for (layer, status), n in sorted(totals.items()):
        print(layer, status, n)
    return int(any(status != "pass" for _, status in totals))


if __name__ == "__main__":
    raise SystemExit(main())
