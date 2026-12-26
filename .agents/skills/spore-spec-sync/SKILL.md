---
name: spore-spec-sync
description: Align the Spore compiler, core stdlib operator prelude, conformance runner, or EVOLUTION.md with spore-spec changes and verify conformance and Agda replay results. Use when tracking spec updates, aligning builtin/os/task contracts, or triaging conformance mismatches; not for unrelated Rust refactors or CI-only edits.
---

# Spore Spec Sync

Keep the Rust compiler, core standard library, and conformance runner aligned
with normative rules owned by `spore-spec`.

## Respect the authority boundary

- `spore-spec` is the single authority for concrete syntax
  (`spec/grammar/spore.ohm` and the normative operator/overload prelude
  `spec/grammar/prelude.sp`), static/dynamic semantics (`spec/semantics.md`),
  conformance cases (`spec/conformance/cases/`), and Agda formal models
  (`proofs/`).
- `spore` owns the core standard library (`stdlib/{builtin,os,task}.sp`, module
  manuals, and translations) as well as the Rust conformance observer and Agda
  replay runners (`tools/conformance/`).
- Never alter a conformance expectation or spec rule to match a compiler
  shortcut; when compiler behavior and spec disagree, triage the root cause and
  record the discrepancy explicitly.

## Maintain the core standard library

- Keep the preloaded overload and operator fixity bindings in
  `stdlib/builtin.sp` (`add`, `multiply`, `same`, and built-in prefix/infix
  operators) aligned with `spore-spec/spec/grammar/prelude.sp`.
- Keep `@doc`, `##`, and `"""` block strings intact in `stdlib/*.sp` so parser
  and checker coverage exercises real documented modules, update
  `stdlib/{README,builtin,os,task}.md` and `stdlib/docs.toml` when public
  interfaces change, and keep spec-backed examples (`stdlib/examples.json`)
  separate from library-only examples (`stdlib/local-examples.toml`).
- Whenever primitive signatures or trusted platform contracts (`os.encode_utf8`,
  `task.run`) change, update the compiler's primitive/platform contract checks
  and add negative tests rejecting unauthorized or mismatched declarations.

## Verify conformance and Agda replay

When a sibling `../spore-spec` checkout is available:

1. Record the exact `spore-spec` revision (`git -C ../spore-spec rev-parse HEAD`)
   and `spore` revision being tested.
2. Build both the interpreter and native observers plus platform examples:
   `cargo build --locked -p sporec-driver --example observe --example platform_events --example platform_resources`
   and `cargo build --release --locked -p sporec-driver --example observe_native`.
3. Run [`tools/conformance/rust_observer.py`](../../../tools/conformance/rust_observer.py)
   against `--spec ../spore-spec/spec` using `spore-spec`'s Python environment
   for **both** `target/debug/examples/observe` and
   `target/release/examples/observe_native`, and check both verdict summaries
   (passes, failures, unknowns, uncovered, crashes).
4. Run [`tools/conformance/replay_rust.py`](../../../tools/conformance/replay_rust.py)
   with `--spec-repo ../spore-spec` when arithmetic, UTF-8 encoding, state
   machines, tuple matching, cancellation/cleanup, racing, or platform
   isolation changed, and run
   `uv run --project ../spore-spec python -m unittest discover -s tools/conformance`
   to verify observer and documentation-evidence tests.
5. When advancing the synced `spore-spec` baseline, update the pinned
   `spore-spec` commit SHA in
   [`.github/workflows/ci-conformance.yml`](../../../.github/workflows/ci-conformance.yml)
   and [`tools/conformance/README.md`](../../../tools/conformance/README.md).
6. Never commit generated observation artifacts into either repository unless
   explicitly requested.

If `../spore-spec` or Agda is unavailable in the current environment, state that
gap explicitly in the validation summary rather than claiming spec alignment.

## Record direction changes

When a sync introduces a real shift in compiler architecture, surface syntax, or
host contracts, append or consolidate a dated entry in
[EVOLUTION.md](../../../EVOLUTION.md) (`### 触发`, `### 变化`, `### 理由`) and
verify with `zendev evolution check` if installed.
