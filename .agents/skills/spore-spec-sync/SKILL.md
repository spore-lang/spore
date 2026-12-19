---
name: spore-spec-sync
description: Align the Spore compiler, bundled stdlib sources, conformance observer, or EVOLUTION.md with spore-spec changes and verify conformance and Agda replay results. Use when tracking spec updates, syncing builtin/os/task modules, or triaging conformance mismatches; not for unrelated Rust refactors or CI-only edits.
---

# Spore Spec Sync

Keep the Rust implementation aligned with normative rules owned by `spore-spec`
without silently drifting language rules or stdlib sources.

## Respect the authority boundary

- `spore-spec` is the single authority for concrete syntax (`spec/grammar/spore.ohm`),
  static/dynamic semantics (`spec/semantics.md`), conformance cases
  (`spec/conformance/cases/`), Agda formal models (`proofs/`), and core stdlib
  contracts (`spec/stdlib/{builtin,os,task}.sp`).
- `spore` implements, checks, executes, and reports observations against those
  rules. Never alter a conformance expectation or spec rule to match a compiler
  shortcut; when compiler behavior and spec disagree, triage the root cause and
  record the discrepancy explicitly.

## Sync bundled standard library modules

- Treat `spore-spec/spec/stdlib/{builtin,os,task}.sp` as the upstream source of
  truth for core language-coupled stdlib modules.
- Do not maintain hand-stripped or renamed forks in `spore`. Keep bundled
  `builtin.sp`, `os.sp`, and `task.sp` verbatim from a recorded `spore-spec`
  commit (including `@doc`, `##`, and `"""` block strings) so parser and checker
  coverage exercises the real normative text.
- Whenever primitive signatures or trusted platform contracts (`os.encode_utf8`,
  `task.run`) change, update the compiler's primitive/platform contract checks
  and add negative tests rejecting unauthorized or mismatched declarations.

## Verify conformance and Agda replay

When a sibling `../spore-spec` checkout is available:

1. Record the exact `spore-spec` revision (`git -C ../spore-spec rev-parse --short HEAD`)
   and `spore` revision being tested.
2. Run the conformance observer script (`tests/rust_observer.py`) against the
   built observer binary and check the verdict summary (passes, failures,
   unknowns, crashes).
3. Run the Agda replay script (`tests/replay_rust.py`) when arithmetic, UTF-8
   encoding, state machines, tuple matching, cancellation/cleanup, racing, or
   platform isolation changed.
4. Never commit generated observation artifacts back into `spore-spec` unless
   explicitly requested.

If `../spore-spec` or Agda is unavailable in the current environment, state that
gap explicitly in the validation summary rather than claiming spec alignment.

## Record direction changes

When a sync introduces a real shift in compiler architecture, surface syntax, or
host contracts, append or consolidate a dated entry in
[EVOLUTION.md](../../../EVOLUTION.md) (`### 触发`, `### 变化`, `### 理由`) and
verify with `zendev evolution check` if installed.
