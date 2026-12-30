---
name: spore-spec-sync
description: Align the Spore compiler, core stdlib operator prelude, conformance runner, or EVOLUTION.md with spore-spec changes and verify conformance and Agda replay results. Use when tracking spec updates, aligning stdlib contracts, or triaging conformance mismatches in the `spore` repo; not for unrelated Rust refactors or CI-only edits.
---

# Spore Spec Sync

Keep the Rust compiler, core standard library, and conformance runner aligned
with normative rules owned by `spore-spec`.

## Respect the authority boundary

- `spore-spec` is the single authority for concrete syntax, the normative
  operator/overload prelude, static/dynamic semantics, conformance cases, and
  Agda formal models (follow its root authority table to locate exact files).
- `spore` owns the bundled standard library (`stdlib/`), module documentation
  and translations, and the Rust conformance observers and Agda replay runners
  (`tools/conformance/`).
- Never alter a conformance expectation or spec rule to match a compiler
  shortcut; when compiler behavior and spec disagree, triage the root cause and
  record the discrepancy explicitly.

## Maintain the core standard library

- Keep preloaded overload and operator fixity bindings in the bundled standard
  library aligned with `spore-spec`'s normative prelude.
- Keep doc annotations and block strings intact in stdlib sources so parser and
  checker coverage exercises real documented modules; update stdlib manuals and
  translations when public interfaces change, and keep spec-backed examples
  separate from library-only examples.
- Whenever primitive signatures or trusted platform contracts change, update
  the compiler's primitive/platform contract checks and add negative tests
  rejecting unauthorized or mismatched declarations.

## Verify conformance and Agda replay

Match evidence to the Spore and spec revisions under review. Use
`tools/conformance/README.md` for the commands and check the observer matrix
in `.github/workflows/ci-conformance.yml`.

- For conformance claims, inspect the verdict summaries for both interpreter
  and native observers, including unknowns, uncovered cases and crashes.
  Reuse matching runs and run missing observers. The default PR job covers
  the interpreter. Native application tests exercise a different suite.
- For changes to modeled evaluation, arithmetic, encoding, matching, task
  transitions or host isolation, check the relevant Agda replays separately.
  Run the runner unit tests when changing the runner.
- When advancing the baseline, update the pinned spec revision in CI and
  conformance documentation together.

State any missing evidence and limit claims accordingly. Keep generated
observations out of both repositories unless explicitly requested.

## Record direction changes

When a sync introduces a real shift in compiler architecture, surface syntax, or
host contracts, append or consolidate a dated entry in root `EVOLUTION.md`
following the repository's evolution format and validate it through the
repository checks.
