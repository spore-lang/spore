"""Replay fixed dependent applications from source through signed managed code."""

from __future__ import annotations

import argparse
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path
from tempfile import mkdtemp

HERE = Path(__file__).resolve().parent
DIRECT = "recursive-siblings-dependent"
GUARDED = "recursive-result-conditional-call"
INDEXED = "recursive-result-mixed-indices"
INDEXED_CLIENT = b"""
type Indexed[a: Int] {
    pub field anchor: Int;
    pub erased field same: anchor ~= a;
    pub field value: Int;
}

type Gap[b: Int, y: Int] {
    pub field value: Int;
    pub erased field ok: value ~= (b - y);
}

fn main() -> Int {
    match visit[i => Int, (i, a) => Indexed[a], (i, a, y) => Gap[a, y.value]](
        [8, 13], 5, 2,
        (i, a) => a + i,
        (i, a, y) => Gap[a, y.value] { value: a - y.value, ok: refl(a - y.value) },
        (i, a) => Indexed[a] { anchor: a, same: refl(a), value: i - a },
        (i, a, y, w) => Indexed[a + i] { anchor: a + i, same: refl(a + i), value: a + w.value },
        (i, a, l, r) => Indexed[a] { anchor: a, same: refl(a), value: l.value + r.value },
        (i, a) => Indexed[a + i] { anchor: a + i, same: refl(a + i), value: a + i },
    ) {
        Option[Indexed[2 + 5]].Some { value: let x } => x.value,
        Option[Indexed[2 + 5]].None {} => 0,
    }
}
"""


def caller(guard: bool | None, seed: int = 2) -> bytes:
    guarded = guard is not None
    # Client.render checks the complete snapshot, including every callback.
    prefix = "match " if guarded else ""
    flag = f"{str(guard).lower()}, " if guarded else ""
    tail = ""
    if guarded:
        tail = """ {
        Option[Int].None {} => 0,
        Option[Int].Some { value: let x } => x,
    }"""
    return f"""
type Gap[b: Int, y: Int] {{
    pub field value: Int;
    pub erased field ok: value ~= (b - y);
}}

fn main() -> Int {{
    {prefix}fold[i => Int, i => Int, (i, b, y) => Gap[b, y]](
        [8, 13], {flag}5, {seed},
        (i, a, x) => a + x,
        (i, b, y) => Gap[b, y] {{ value: b - y, ok: refl(b - y) }},
        (i, b, y, d) => b + d.value,
        (i, a) => i - a,
        (i, a) => i + a,
    ){tail}
}}
""".encode("ascii")


def snapshot(directory: Path, raw: bytes, client: bytes) -> None:
    subprocess.run(
        [sys.executable, "-I", "-B", HERE / "replay_sources.py", "--stdin", "--compare"],
        cwd=directory,
        input=raw,
        check=True,
    )
    with (directory / "main.sp").open("xb") as stream:
        stream.write(raw + client)


def observe(work: Path, package: str, test: str) -> None:
    subprocess.run(
        [
            "cargo", "test", "--locked", "-p", package, "--lib", test, "--",
            "--ignored", "--exact", "--nocapture",
        ],
        env=dict(os.environ, SPORE_REPLAY_DIR=str(work), SPORE_CACHE="off"),
        check=True,
    )


def prove(work: Path, *names: str) -> None:
    for src in (HERE / "native").glob("*.agda"):
        shutil.copyfile(src, work / src.name)
    for name in names:
        subprocess.run(
            [
                "agda", "--safe", "--without-K", "--warning=error", "--no-libraries",
                "-i", ".", "-i", work.parent / "proofs", f"{name}.agda",
                "+RTS", "-M4G", "-A16m", "-RTS",
            ],
            cwd=work,
            check=True,
        )


def replay(work: Path, raw: bytes, client: bytes, theorem: str) -> None:
    work.mkdir()
    snapshot(work, raw, client)
    observe(work, "sporec-typeck", "replay_calls::program::emit_application")
    observe(work, "sporec-driver", "build::replay::emit")
    # Release the import graph and the two large symbolic reductions
    # between processes. Only the spec and Agda primitives are shared.
    stem = "Indexed" if theorem == "Mixed" else theorem
    prove(work, "ObservedSources", "ObservedImage", f"{stem}Source", f"{stem}Code", theorem)
    print(f"Verified {work.name} with {theorem}.end-to-end", flush=True)


def swap_both(raw: bytes) -> bytes:
    left = b"join, alt, k);"
    right = b"join, k, alt);"
    if raw.count(left) != 1 or raw.count(right) != 1 or raw.index(left) > raw.index(right):
        raise ValueError("expected a callback swap in the second call only")
    return raw.replace(left, right)


def negative(root: Path, direct: bytes) -> None:
    # At seed zero, both binaries and both interpreters print the same number.
    # A different input refutes the function-level contract of the mutant.
    reference, mutant = root / "reference", root / "mutant"
    for work, program in ((reference, direct), (mutant, swap_both(direct))):
        work.mkdir()
        (work / "main.sp").write_bytes(program + caller(None, seed=0))
        observe(work, "sporec-driver", "build::replay::emit")
    if subprocess.check_output([reference / "app"]) != subprocess.check_output([mutant / "app"]):
        raise ValueError("the negative control must be indistinguishable by output alone")
    prove(mutant, "Counterexample")
    print("Proved Counterexample.reject despite matching outputs", flush=True)


def main() -> None:
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--keep", action="store_true")
    args = cli.parse_args()
    if (sys.platform, platform.machine()) != ("darwin", "arm64"):
        cli.error("the managed instruction replay currently requires an Apple Silicon Mac")
    if not os.environ.get("SPORE_SPEC"):
        cli.error("set SPORE_SPEC to a trusted spore-spec checkout")
    spec = Path(os.environ["SPORE_SPEC"]).resolve()
    Path(".artifacts").mkdir(exist_ok=True)
    root = Path(mkdtemp(dir=".artifacts", prefix="native.")).resolve()
    keep = False
    try:
        shutil.copytree(spec / "proofs", root / "proofs", ignore=shutil.ignore_patterns("*.agdai"))
        (root / "data").mkdir()
        os.environ["Agda_datadir"] = str(root / "data")
        subprocess.run(["agda", "--setup"], stdout=subprocess.DEVNULL, check=True)
        cases = spec / "spec/conformance/cases/static/accept"
        direct = (cases / f"{DIRECT}.sp").read_bytes()
        guarded = (cases / f"{GUARDED}.sp").read_bytes()
        replay(root / DIRECT, direct, caller(None), "Direct")
        replay(root / GUARDED, guarded, caller(True), "Guarded")
        replay(root / f"{GUARDED}-false", guarded, caller(False), "Guarded")
        replay(root / INDEXED, (cases / f"{INDEXED}.sp").read_bytes(), INDEXED_CLIENT, "Mixed")
        negative(root, direct)
        keep = args.keep
        if keep:
            print(f"Kept {root}")
    finally:
        if not keep:
            shutil.rmtree(root)


if __name__ == "__main__":
    main()
