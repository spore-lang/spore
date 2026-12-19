"""Check finite Rust observations by constructing safe Agda proof obligations.

Requires Agda 2.9.0 on PATH and a local spore-spec checkout providing proofs/
(and spec/ when checking staged-plan and race fixtures). The observer only
receives Spore sources. Neither a reference evaluator nor a table of expected
results is needed for Agda. The optional full scalar sweep separately compares
the same observer with Python UTF-8.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
from collections.abc import Iterator
from pathlib import Path
from tempfile import TemporaryDirectory

from rust_observer import run

HEADER = """{-# OPTIONS --safe --without-K #-}
module Observed where
open import Foundation
open import Arithmetic.Integer using (pos; neg)
open import Replay
import Platform.Encoding as UTF8
import Platform.Instances
import Platform.Process as Process
import Task.Race
import Task.Submission
import Platform.Services
module Reads = Task.Submission.Reads
module Service = Platform.Services.MemoryClock.Example
module Demo = Platform.Instances.Console
module Race = Task.Race.ToolTimer
"""


def observe(binary: Path, source: str, binding: str = "main") -> str:
    reply = run(binary, {"stage": "dynamic", "source": source, "bindings": [binding]})
    values = reply.get("values")
    if reply.get("ok") is True and isinstance(values, dict) and not reply.get("errors"):
        value = values.get(binding)
        if isinstance(value, str):
            return value
    raise ValueError(f"failed observation {reply!r} for {source}")


# Only validated numbers cross into the generated module. In particular
# no source, diagnostic or pretty-printed expression is copied into Agda.
def integer(n: int) -> str:
    return f"(pos {n})" if n >= 0 else f"(neg {-1 - n})"


def nat(value: str) -> str:
    if not re.fullmatch(r"[0-9]+", value):
        raise ValueError(f"invalid natural {value!r}")
    return value


def pair(value: str) -> str:
    match = re.fullmatch(r"\((-?[0-9]+), (-?[0-9]+)\)", value)
    if not match:
        raise ValueError(f"invalid pair {value!r}")
    x, y = map(int, match.groups())
    return f"({integer(x)} , {integer(y)})"


def journal(value: str) -> list[int]:
    item = re.compile(r"List\[Int\]\.Item \{ value: ([0-9]+), rest: ")
    numbers = []
    offset = 0
    while match := item.match(value, offset):
        numbers.append(int(match[1]))
        offset = match.end()
    if value[offset:] != "List[Int].Empty {}" + " }" * len(numbers):
        raise ValueError(f"invalid journal {value!r}")
    return numbers


def events(value: str) -> str:
    return "(" + "".join(f"{n} ∷ " for n in journal(value)) + "[])"


def resources(value: str) -> str:
    # Inverse of the journal encoding, independent of the scenario.
    def event(code: int) -> str:
        if code == 0:
            return "Log.continued"
        if code % 2:
            return f"Log.acquired {code // 2}"
        return f"Log.released {code // 2 - 1}"

    return "(" + "".join(f"{event(n)} ∷ " for n in journal(value)) + "[])"


def divisions(binary: Path) -> Iterator[tuple[str, str]]:
    for x in (-17, -9, -6, -1, 0, 1, 6, 9, 17):
        for d in (-5, -3, -2, -1, 1, 2, 3, 5):
            source = f"static main = (({x}) / ({d}), ({x}) % ({d}));"
            result = pair(observe(binary, source))
            yield f"Division {integer(x)} {integer(d)} {result}", "division tt refl"


def text_sample(binary: Path, text: str) -> tuple[str, str]:
    escapes = str.maketrans(
        {"\\": r"\\", '"': r"\"", "\0": r"\0", "\n": r"\n", "\r": r"\r", "\t": r"\t"}
    )
    literal = text.translate(escapes)
    source = f"""
        import os;
        fn bytes(s: Str) -> List[Int] {{
            List.inductor[os.Byte](_ => List[Int], [],
                (b, _, rest) => List[Int].Item {{ value: b.value, rest: rest }},
                os.Path.from_text(s).bytes)
        }}
        static sample: Str = "{literal}";
        static scalars = Str.scalars(sample);
        static main = bytes(sample);
    """
    reply = run(binary, {"stage": "dynamic", "source": source, "bindings": ["scalars", "main"]})
    values = reply.get("values")
    if reply.get("ok") is True and isinstance(values, dict) and not reply.get("errors"):
        scalars, encoded = values.get("scalars"), values.get("main")
        if isinstance(scalars, str) and isinstance(encoded, str):
            return scalars, encoded
    raise ValueError(f"failed scalar or byte observation for {text[:8]!r}…")


def scalar_batches() -> Iterator[range]:
    # Skip the surrogate interval. Bound the size of each rendered List[Int].
    size = 4096
    for start, end in ((0, 0xD800), (0xE000, 0x110000)):
        for first in range(start, end, size):
            yield range(first, min(first + size, end))


def check_all_scalars(binary: Path) -> tuple[int, int]:
    """Compare the actual VM with Python separately from the Agda proof obligations."""
    count = length = 0
    for batch in scalar_batches():
        text = "".join(map(chr, batch))
        codes, encoded = text_sample(binary, text)
        if journal(codes) != list(batch):
            raise ValueError(f"scalar mismatch in batch starting at U+{batch.start:04X}")
        data = bytes(journal(encoded))
        if data != text.encode("utf-8"):
            raise ValueError(f"UTF-8 mismatch in batch starting at U+{batch.start:04X}")
        count += len(batch)
        length += len(data)
    return count, length


def encodings(binary: Path) -> Iterator[tuple[str, str]]:
    # Include both sides of every width boundary, the surrogate gap,
    # embedded NUL, and distinct canonically equivalent spellings.
    for text in (
        "",
        "A\0B",
        "\x7f\u0080",
        "\u07ff\u0800",
        "\ud7ff\ue000",
        "\uffff\U00010000",
        "\U0010ffff",
        "é",
        "e\u0301",
        "Aé中𠮷",
    ):
        codes, encoded = text_sample(binary, text)
        scalars = "(" + "".join(f"{ord(c)} ∷ " for c in text) + "[])"
        valid = "(" + "tt , " * len(text) + "tt)"
        actual = events(codes)
        observed = events(encoded)
        yield f"UTF8.Checked {scalars} {actual} {observed}", f"UTF8.verify {valid} refl refl"


def machine_simulations(binary: Path) -> Iterator[tuple[str, str]]:
    for trace in ((), (1,), (2, 3, 5), (0, 7, 1, 4)):
        items = ", ".join(str(n) for n in trace)
        agda_list = "(" + "".join(f"{n} ∷ " for n in trace) + "[])"
        source = f"""
            import task;
            fn reply(q: Int) -> Type {{ Unit }}
            static counter: task.Machine[Int, Int, task.Task[Int, reply, Unit]] =
                task.Machine[Int, Int, task.Task[Int, reply, Unit]] {{
                    initial: 0,
                    update: (s, e) => (s + e, [task.Task.done[Int, reply, Unit](())]),
                }};
            static main = task.Machine.simulate[Int, Int, task.Task[Int, reply, Unit]](
                counter, [{items}]
            );
        """
        result = nat(observe(binary, source))
        yield (
            f"MachineReplay.VerifiedSimulate {agda_list} {result}",
            f"MachineReplay.verify-simulate {{evs = {agda_list}}} refl",
        )


def structured(binary: Path) -> Iterator[tuple[str, str]]:
    source = (Path(__file__).parent / "observers/structured.sp").read_text(encoding="utf-8")
    for binding, rows in (
        ("short", "short"),
        ("retry", "retry"),
        ("strict", "strict-pair"),
        ("guard", "guard"),
    ):
        trace = events(observe(binary, source, binding))
        yield (
            f"TupleReplay.Verified TupleReplay.{rows} {trace}",
            f"TupleReplay.verify TupleReplay.{rows} refl refl",
        )
    for binding, theorem, proof in (
        ("normal", "Nested.VerifiedNormal", "Nested.verify-normal"),
        ("cancelled", "Nested.VerifiedCancelled", "Nested.verify-cancelled"),
        ("acquired", "Racing.VerifiedRace", "Racing.verify-race"),
        ("uncommitted", "Uncommitted.Verified", "Uncommitted.verify"),
    ):
        trace = resources(observe(binary, source, binding))
        yield f"{theorem} {trace}", f"{proof} refl"


def natural_tuple(value: str, size: int) -> str:
    if not (value.startswith("(") and value.endswith(")")):
        raise ValueError("expected a tuple")
    fields = value[1:-1].split(", ")
    if len(fields) != size:
        raise ValueError("unexpected tuple size")
    return " ".join(nat(x) for x in fields)


def tickets(binary: Path, source: str) -> Iterator[tuple[str, str]]:
    # Only a rejected old ticket satisfies this check. A parse or type
    # failure and a numerical result are both incorrect observations.
    replay = run(binary, {"stage": "dynamic", "source": source, "bindings": ["replayed"]})
    if (
        replay.get("ok") is not True
        or replay.get("errors")
        != {"replayed": "driver returned a stale, foreign or repeated ticket"}
        or replay.get("values")
    ):
        raise ValueError(f"expected rejection of consumed ticket, got {replay!r}")
    for binding, payload in (("fresh", 20), ("bad_data", 10)):
        observed = natural_tuple(observe(binary, source, binding), 2)
        yield f"Reads.Verified {payload} {observed}", "Reads.verify refl refl"


def services(output: str) -> tuple[str, str]:
    # The example's host journal is outside the source language. Decode
    # only a closed vocabulary of labels, an integer and raw octets.
    sample = json.loads(output)
    if not isinstance(sample, list) or len(sample) != 3:
        raise ValueError("expected one platform sample")
    result, trace, data = sample
    if not isinstance(result, str) or not isinstance(trace, list) or not isinstance(data, list):
        raise ValueError("invalid sample shape")
    labels = {
        "open": "opened",
        "close": "closed",
        "stale": "stale",
        "tick": "tick",
        "read": "success",
    }
    if not all(isinstance(e, str) and e in labels for e in trace):
        raise ValueError("unknown platform event")
    if not all(type(b) is int and 0 <= b < 256 for b in data):
        raise ValueError("expected raw bytes")
    event_list = "(" + "".join(f"Service.{labels[e]} ∷ " for e in trace) + "[])"
    octets = "(" + "".join(f"{b} ∷ " for b in data) + "[])"
    return f"Service.Verified {nat(result)} {event_list} {octets}", "Service.verify refl refl refl"


def scope_results(binary: Path) -> Iterator[tuple[str, str]]:
    source = (Path(__file__).parent / "observers/decisions.sp").read_text(encoding="utf-8")
    yield from tickets(binary, source)
    for binding, work, expose in (
        ("content", "content", "id"),
        ("handle", "handle", "id"),
        ("captured", "captured", "(λ f → f tt)"),
        ("now", "now", "id"),
        ("deferred", "later", "ScopeReplay.execute"),
    ):
        result = pair(observe(binary, source, binding))
        yield (
            f"ScopeReplay.Observed ScopeReplay.{work} {expose} {result}",
            f"ScopeReplay.verify ScopeReplay.{work}-trace refl",
        )


def race_results(binary: Path, spec: Path) -> Iterator[tuple[str, str]]:
    source = (spec / "conformance/cases/dynamic/ok/task-race-order.sp").read_text(encoding="utf-8")
    plan = (spec / "conformance/cases/dynamic/ok/task-request-then.sp").read_text(encoding="utf-8")
    stages = natural_tuple(observe(binary, plan, "stages"), 3)
    yield f"ScopeReplay.Stages {stages}", "ScopeReplay.verify-stages refl refl refl"
    for binding, order, task in (
        ("no_submit", "timer-first", "immediate-left"),
        ("stop_first", "timer-first", "immediate-right"),
        ("buffered", "during-close", "job"),
        ("tool_first", "after-close", "job"),
        ("timer_first", "timer-first", "job"),
        ("already_acquired", "acquisition-raced", "job"),
    ):
        result = nat(observe(binary, source, binding))
        yield f"Race.observed Race.{order} Race.{task} ≡ {result}", "refl"


def platform_jobs(binary: Path, spec: Path) -> Iterator[tuple[str, str]]:
    policy = (spec / "conformance/cases/dynamic/ok/process-instance-policy.sp").read_text(
        encoding="utf-8"
    )
    instances_seen = natural_tuple(observe(binary, policy, "instances"), 4)
    yield f"Process.PolicyReplay.Instances {instances_seen}", "refl , refl , refl , refl"
    raw = natural_tuple(observe(binary, policy, "direct"), 3)
    yield f"Process.PolicyReplay.Direct {raw}", "refl , refl , refl"
    source = (spec / "conformance/cases/dynamic/ok/task-stream.sp").read_text(encoding="utf-8")
    for name, fuel in (("none", 0), ("limited", 2), ("ended", 4)):
        fields = natural_tuple(observe(binary, source, name), 2)
        yield f"StreamReplay.Verified {fuel} {fields}", f"StreamReplay.verify {fuel} refl refl"
    fields = natural_tuple(observe(binary, source, "cancelled"), 2)
    yield f"StreamReplay.Cancelled {fields}", "refl , refl"
    twice = nat(observe(binary, source, "repeated"))
    yield f"StreamReplay.repeated ≡ {twice}", "refl"


def report(output: str) -> tuple[str, str]:
    value = nat(output.removesuffix("\n"))
    return f"Process.Report.Verified {value}", "Process.Report.verify refl"


def buffers(output: str) -> str:
    # The only messages sent by this replay are decimal strings. Never
    # splice arbitrary output from the hosted application into Agda.
    def items(values: object) -> str:
        if not isinstance(values, list) or not all(isinstance(item, str) for item in values):
            raise ValueError("expected a sequence of messages")
        if not values:
            return "[]"
        return "(" + "".join(f'"{nat(item)}" ∷ ' for item in values) + "[])"

    pair_items = json.loads(output)
    if not isinstance(pair_items, list) or len(pair_items) != 2:
        raise ValueError("expected two instances")
    return f"({items(pair_items[0])} , {items(pair_items[1])})"


def instances(binary: Path) -> tuple[str, str]:
    response = subprocess.run(
        [binary, "1", "2", "3"], check=True, capture_output=True, text=True, timeout=30
    )
    return f"Demo.Both.play Demo.schedule ([] , []) ≡ {buffers(response.stdout)}", "refl"


def module(claims: list[tuple[str, str]]) -> str:
    if not claims:
        raise ValueError("no observations")
    return HEADER + "".join(
        f"\ncase-{i} : {goal}\ncase-{i} = {proof}\n" for i, (goal, proof) in enumerate(claims)
    )


def resolve_paths(
    spec_repo: Path | None, spec: Path | None, proofs: Path | None
) -> tuple[Path | None, Path]:
    repo = spec_repo.resolve(strict=True) if spec_repo else None
    resolved_spec = (
        spec.resolve(strict=True)
        if spec
        else (repo / "spec").resolve(strict=True)
        if repo
        else None
    )
    if proofs:
        resolved_proofs = proofs.resolve(strict=True)
    elif repo:
        resolved_proofs = (repo / "proofs").resolve(strict=True)
    elif resolved_spec and (resolved_spec.parent / "proofs").is_dir():
        resolved_proofs = (resolved_spec.parent / "proofs").resolve(strict=True)
    else:
        resolved_proofs = Path("../spore-spec/proofs").resolve(strict=True)
        default_spec = resolved_proofs.parent / "spec"
        if resolved_spec is None and default_spec.is_dir():
            resolved_spec = default_spec.resolve(strict=True)
    return resolved_spec, resolved_proofs


def main() -> None:
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--observer", required=True, type=Path)
    cli.add_argument(
        "--spec-repo",
        type=Path,
        help="spore-spec checkout root containing spec/ and proofs/",
    )
    cli.add_argument(
        "--spec",
        type=Path,
        help="directory with task, race and stream fixtures",
    )
    cli.add_argument(
        "--proofs",
        type=Path,
        help="proofs directory passed to Agda (-i)",
    )
    cli.add_argument("--batch-report", type=Path, help="compiled Unix batch report example")
    cli.add_argument("--platform-events", type=Path, help="compiled platform_events example")
    cli.add_argument("--platform-resources", type=Path, help="compiled platform_resources example")
    cli.add_argument(
        "--all-scalars", action="store_true", help="also compare every scalar with Python UTF-8"
    )
    args = cli.parse_args()
    binary = args.observer.resolve(strict=True)
    spec_dir, proofs_dir = resolve_paths(args.spec_repo, args.spec, args.proofs)
    claims = [
        *divisions(binary),
        *encodings(binary),
        *machine_simulations(binary),
        *structured(binary),
        *scope_results(binary),
    ]
    if spec_dir:
        claims.extend(race_results(binary, spec_dir))
        claims.extend(platform_jobs(binary, spec_dir))
    else:
        print("Skipping race_results and platform_jobs (no --spec or --spec-repo provided)")
    if args.platform_events:
        claims.append(instances(args.platform_events.resolve(strict=True)))
    for example, parse in ((args.platform_resources, services), (args.batch_report, report)):
        if example:
            response = subprocess.run(
                [example.resolve(strict=True)],
                check=True,
                capture_output=True,
                text=True,
                timeout=30,
            )
            claims.append(parse(response.stdout))
    with TemporaryDirectory() as tmp:
        path = Path(tmp) / "Observed.agda"
        path.write_text(module(claims), encoding="utf-8")
        subprocess.run(
            [
                "agda",
                "--safe",
                "--without-K",
                "--no-libraries",
                "--warning=error",
                "--ignore-interfaces",
                "--no-write-interfaces",
                "-i",
                str(proofs_dir),
                "-i",
                tmp,
                path,
            ],
            check=True,
        )
    print(f"Agda verified {len(claims)} observations")
    if args.all_scalars:
        count, length = check_all_scalars(binary)
        print(f"Matched {count:,} Unicode scalars and {length:,} UTF-8 bytes")


if __name__ == "__main__":
    main()
