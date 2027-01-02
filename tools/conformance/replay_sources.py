"""Bind Agda's fold reader and the checker replay to the same source files."""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

SOURCE = """{-# OPTIONS --safe --without-K #-}
module SourceFolds where

open import Foundation
open import Evidence.Decision using (accepted)
import Inference.Program.BranchSource as Reader
import Inference.Program.SourceCertificate as Check
"""

OBSERVED = """{-# OPTIONS --safe --without-K --two-level #-}
module ObservedSources where

open import Foundation
import Inference.Program.BranchSource as Reader
import SourceFolds
"""


PROOF = """  module Proof = Check.Proven text 128 tt
  module File = Proof.Input
"""
AGREEMENT = """  checkedRun : Proof.Semantics.Execution
  checkedRun = Run.Execution.execute
  module Agrees = Proof.Compared checkedRun"""


def compare(plan: str, result: str) -> str:
    return f"""  same : File.source ≡ Reader.projected Run.problem {plan}.signature {plan}.resultMode {plan}.layout
  same = refl
{result}
"""


def literal(raw: bytes) -> str:
    # Keep CR and LF distinct. No replacement characters, interpolation
    # or user-supplied Agda escapes cross the text boundary.
    if not re.fullmatch(rb"[a-zA-Z0-9_@<>()\[\]{}.,:;=\-> \n\r\t]+", raw):
        raise ValueError("unsupported character in concrete fold")
    text = raw.decode("ascii").replace("\n", r"\n").replace("\r", r"\r").replace("\t", r"\t")
    return f'"{text}"'


def cases(root: Path) -> list[Path]:
    # Selection is independent of the Rust catalog and its output. Every
    # generated import must resolve, including both classes of failures.
    result = []
    for family in ("siblings", "result"):
        for verdict in ("accept", "reject"):
            batch = sorted((root / verdict).glob(f"recursive-{family}-*.sp"))
            if not batch:
                raise ValueError(f"missing {verdict} cases for {family}")
            result.extend(batch)
    return result


def modules(root: Path) -> tuple[str, str]:
    source = [SOURCE]
    observed = [OBSERVED]
    for path in cases(root):
        name = path.stem
        verdict = path.parent.name
        if not re.fullmatch(r"recursive-(siblings|result)-[a-z]+(-[a-z]+)*", name):
            raise ValueError(f"invalid fold name {name!r}")
        case = f"{verdict}-{name}"
        source.append(f"\nmodule {case} where\n  text = {literal(path.read_bytes())}\n")
        observed.append(f"""
module {case} where
  import ObservedProgram.{verdict}.{name} as Image
  open SourceFolds.{case}
  module Run = Image.Example
""")
        plan = "Run"
        if verdict == "accept":
            source.append(PROOF)
            result = AGREEMENT
        else:
            source.append("  module File = Reader.File text tt\n")
            if name == "recursive-siblings-no-descent":
                # It typechecks locally. Only the separate matrix argument
                # refutes well-foundedness of the observed call relation.
                source.append("""  typed = File.checked tt
  refused : accepted (Check.check text 128) ≡ false
  refused = refl
""")
                result = """  alsoTyped : File.Blocks.Typed
  alsoTyped = Run.Failed.checked
  noOrder = Run.Failed.fails tt"""
            else:
                source.append("  rejected = File.denied tt\n")
                observed.append("  module Prefix = Run.EveryCompletion File.unseen File.action\n")
                plan = "Prefix"
                result = """  atCheckerFault : ¬ File.Blocks.Typed
  atCheckerFault = File.contradiction Prefix.failedOperand"""
        observed.append(compare(plan, result))
    return "".join(source), "".join(observed)


def single(raw: bytes) -> tuple[str, str]:
    # Mirror the same modules as the corpus with constant, input-independent names.
    source = SOURCE + f"\nmodule Input where\n  text = {literal(raw)}\n" + PROOF
    observed = OBSERVED + """
import ObservedFold
module Input where
  open SourceFolds.Input
  module Run = ObservedFold.Example
""" + compare("Run", AGREEMENT)
    return source, observed


def create(filename: str, data: bytes) -> None:
    # The mise task runs the reader in a fresh private directory.
    with Path(filename).open("xb") as stream:
        stream.write(data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    inputs = parser.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--spec", type=Path)
    inputs.add_argument("--stdin", action="store_true")
    parser.add_argument("--compare", action="store_true")
    args = parser.parse_args()
    if args.stdin:
        raw = sys.stdin.buffer.read()
        folds, replay = single(raw)
        if args.compare:
            create("input.sp", raw)
    else:
        folds, replay = modules(args.spec / "spec/conformance/cases/static")
    if args.compare:
        create("ObservedSources.agda", replay.encode())
    create("SourceFolds.agda", folds.encode())
