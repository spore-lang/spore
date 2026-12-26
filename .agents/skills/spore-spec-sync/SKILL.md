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

When a local `spore-spec` checkout is available, follow the exact build and
invocation instructions in the conformance runner README under
`tools/conformance/`:

1. Record the exact `spore-spec` and `spore` revisions being tested.
2. Build and run **both** the interpreter and native conformance observers
   against `spore-spec`, checking full verdict summaries (passes, failures,
   unknowns, uncovered, crashes).
3. Run the Agda observation replay runner whenever evaluation, arithmetic,
   encoding, state machines, pattern matching, task cancellation/cleanup, or
   platform isolation changed, and run the conformance runner unit tests in the
   `spore-spec` Python environment.
4. When advancing the synced `spore-spec` baseline, locate and update every
   pinned `spore-spec` revision in conformance CI workflows and conformance
   documentation.
5. Never commit generated observation artifacts into either repository unless
   explicitly requested.

If a local `spore-spec` checkout or Agda is unavailable in the current
environment, state that gap explicitly in the validation summary rather than
claiming spec alignment.

## Record direction changes

When a sync introduces a real shift in compiler architecture, surface syntax, or
host contracts, append or consolidate a dated entry in root `EVOLUTION.md`
following the repository's evolution format and validate it through the
repository checks.
