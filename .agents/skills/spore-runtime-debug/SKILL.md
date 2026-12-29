---
name: spore-runtime-debug
description: Diagnose and fix Rust runtime and codegen bugs in Spore evaluation, native-vs-interpreter parity, resumable Task VM execution, cancellation and cleanup ordering, or multi-instance Platform host drivers. Use for observed runtime failures, hangs, native/interpreter divergences, wrong evaluation order, or host isolation defects in the `spore` repo; not for authoring user Spore programs (use `spore`), pure static type-checking, or CI changes.
---

# Spore Runtime Debug

Isolate runtime defects along exact execution traces before patching the
evaluator, native backend, task executor, or host adapter.

## Reproduce deterministically first

1. Reduce the failure to a small deterministic test program or driver trace
   (avoid relying on wall-clock timing or real filesystem state unless the bug
   is specifically in the OS host adapter).
2. Differential-check native execution against the reference interpreter first
   (`spore run` vs. `spore run --interpret`, or native vs. interpreter
   conformance observers) to separate shared evaluation/VM bugs from native
   lowering or managed runtime ABI bugs.
3. Check whether the failure occurs in pure reduction/evaluation, strict
   tuple/pattern matching, `Task` suspension/resumption, cancellation/cleanup
   unwinding, native codegen/runtime ABI, or platform host linkage.
4. Distinguish static elaboration bugs from runtime execution bugs by inspecting
   the elaborated core term when evaluation produces an unexpected value.

## Trace the runtime contracts

Inspect the exact sequence of observable events across suspension points:

- **Evaluation order**: Arguments (including effectful arguments in erased
  positions) evaluate once in source order. Construct the entire tuple before
  matching, reuse it across arms, and run guards only on pattern success.
- **Structured tasks (`Task` / `Cleanup`)**:
  - `task { ... }` / `await` builds pure data; only `task.run` invokes driver
    operations.
  - In `Bracket`, once acquisition completes, `release` cleanup must run to
    completion before any outer continuation resumes—both on normal exit and
    cancellation.
  - In `Race`, if a losing branch's acquisition completed during cancellation
    (`AlreadyCompleted`), its buffered reply must still be cleaned up before the
    winner's continuation proceeds.
  - In `All`, initial requests submit in input order and results return in input
    order; outer cancellation unwinds active children and runs registered
    cleanups completely.
- **Resumable VM and platform hosts**:
  - Verify blocking and step-driven/callback drivers share the same VM state
    transitions and produce identical event logs for the same reply sequence.
  - Verify `Wake` / ticket provenance rejects or ignores stale completions and
    that multiple linked platform instances never leak mutable host state across
    instances.

## Verify the fix

1. Add a regression test asserting the full event trace and final return value
   (not just exit code or final value alone), and verify the test fails before
   the fix.
2. Exercise both blocking and interleaved/callback driver modes whenever task
   resumption or platform state is touched.
3. Run the repository test and static checks from `mise.toml`; if a local
   `spore-spec` checkout is available, re-run the Agda observation replay suite
   for both interpreter and native observers on affected scenarios.
