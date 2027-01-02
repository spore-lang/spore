---
name: spore-verify
description: >-
  Use Spore as a lightweight formal specification language (with `@{}` decision holes and
  compile-time proofs) and L1/L2 batch differential verification oracle for non-Spore codebases
  (Python, Rust, Go, TypeScript, C++). Trigger when verifying multi-dimensional configuration
  matrices, multi-state or idempotent state machines, exact byte/interval/index/layout math,
  or design trade-offs during implementation or code review. Do not use for authoring Spore
  applications or pure Spore theorem libraries (use `spore`), or for simple pass-through flags,
  I/O and parser glue, or per-call subprocess forks in production hot paths.
---

# Spore Formal Contract & Differential Verification (`spore-verify`)

Use **Spore** on demand for two jobs alongside a non-Spore host codebase: **high-density formal contract expression** (replacing verbose prose) and **discrete decision-kernel differential verification** (catching boundary, state-transition, and combinational bugs missed by ordinary unit tests).

See [references/syntax-and-pitfalls.md](references/syntax-and-pitfalls.md) for the self-contained pure-kernel syntax card and pitfalls, [references/differential-testing.md](references/differential-testing.md) for L2 batch differential patterns, and [scripts/spore_check.sh](scripts/spore_check.sh) for the deterministic checker helper.

## Activation & Skip Gate (Default Off)

Enable Spore only when the target logic matches at least one criterion on the left. Otherwise skip it and record the reason explicitly in review/report notes instead of writing `.sp` files just to fill a checklist:

| Enable when (any one matches) | Skip / forbid |
| --- | --- |
| **>= 3-dimensional config validity / mutual-exclusion matrix** (multi-flag constraints, policy matrices) | 1-2 field pass-throughs, pure refactors, deduplication, renaming, pure docs or tests |
| **Multi-state / idempotent state machine** (retry/backoff, lifecycle, resume guards, recovery rules) | Cache, filesystem, symlink, object-store, or adapter glue; JSON, YAML, Protobuf, HTTP, or SQLite parsing |
| **Exact byte / interval / index / layout math** (chunking windows, time windows, offset alignment) | Large I/O, RPC, tensor/GPU numerics, or per-call subprocess forks in production hot paths |
| **Unresolved design trade-off**: pin outer laws and compare candidate policies via `@{}` decision holes | Single obvious fix, or simple branching already covered by 1-2 parameterized host unit tests |

Inside the `spore` repository itself, this same gate applies to non-Spore compiler, driver, CLI, C-ABI, and release/tooling decision kernels (never for pure `.sp` language tests, which belong to `spore`), pointing `SPORE_BIN` at a locally built `spore` binary when iterating on unreleased changes.

## Hard Guardrails

1. **Size cap:** Inline contract excerpts stay within **15-30 lines**; single-file sandbox `.sp` specs stay within **30-120 lines**. Exceeding this limit means the model is too broad — narrow it to the highest-risk invariants instead of mirroring ancillary structures.
2. **`contract-first` anti-circularity:** Write the `.sp` contract from requirements, public contracts, and boundary laws *before* comparing against the host implementation. Never translate existing implementation code line-by-line just to obtain a tautological `0 mismatches`.
3. **Zero-pollution sandbox:** Keep temporary `.sp` specs and harness scripts under `<abs-git-dir>/spore-verify/<topic>/` (inside `.git/`, never dirtying the working tree) or `/tmp/spore-verify/<topic>/` outside Git. Only commit `.sp` files into the repository when the user explicitly requests a long-lived verified core.

## Workflow

### Role 1: High-Density Formal Contract

Write 15-30 lines of valid pure Spore in design notes or review briefs so humans and reviewers share one unambiguous specification:

- Use `cases` to exhaustively enumerate modes and states.
- Separate pure, total, terminating decision kernels (`->`) from side-effecting shells (`~>`).
- Use `when (cond)` and `erased` to carry zero-runtime-cost compile-time evidence.
- Use `~=` to lock universal laws and forbidden input combinations.
- Leave disputed policy branches as `@{}` decision holes and test candidate expressions offline with `spore check-fill <file.sp> --hole <id> --expr '<candidate>'`.

### Role 2: Differential Oracle (L1 + L2)

1. **L1 — Zero-dependency single-file core (default):** No `spore.toml` and no network required. Write `<sandbox>/<topic>.sp` and run:

   ```bash
   bash "<abs-skill-dir>/scripts/spore_check.sh" "<sandbox>/<topic>.sp"
   # Optional flags: --format | --interpret | --build <out-bin> | --skip-test | --require-test
   ```

   This runs `spore check --json` (type, purity, termination, erasure, and proof checking) and `spore test` (when `fn test_*() -> Bool` definitions exist). Pass `--interpret` (with a zero-argument `fn main()` or `static main`) to cross-check native codegen against the reference interpreter.

2. **L2 — Batch differential testing vs. host implementation:** Follow the **batch-output rule** to avoid per-call subprocess startup overhead: emit the entire boundary grid plus 1k-20k fixed-seed vectors from one Spore invocation, then parse and compare once in the host language harness. See [references/differential-testing.md](references/differential-testing.md).

   Treat every mismatch as high-confidence: decide whether it is a host implementation bug or a specification misunderstanding. When it is a host bug, lock the minimal counterexample into a parameterized host regression unit test, fix the implementation, and rerun until `0 mismatches`.

## Exit Codes & Graceful Degradation

[scripts/spore_check.sh](scripts/spore_check.sh) enforces strict exit codes:

- `0` = `PASS`
- `1` = `FAIL` (type, proof, test, build, or native-vs-interpreter mismatch, or invalid invocation)
- `2` = `UNAVAILABLE` (`spore` CLI not found)

When the script exits `2`, do **not** block the host workflow: keep the Role 1 formal contract excerpt, downgrade Role 2 to equivalent parameterized boundary unit tests in the host language, and explicitly report the missing `spore` CLI gap (see installation hints in [references/syntax-and-pitfalls.md](references/syntax-and-pitfalls.md)).
