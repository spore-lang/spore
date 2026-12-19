---
name: spore-runtime-debug
description: Diagnose and fix bugs in Spore evaluation, resumable Task VM execution, cancellation and cleanup ordering, or multi-instance Platform host drivers. Use for observed runtime failures, hangs, wrong evaluation order, or host isolation defects; not for pure static type-checking or CI changes.
---

# Spore Runtime Debug

Isolate runtime defects along exact execution traces before patching the
evaluator, task executor, or host adapter.

## Reproduce deterministically first

1. Reduce the failure to a small deterministic test program or driver trace
   (avoid relying on wall-clock timing or real filesystem state unless the bug
   is specifically in the OS host adapter).
2. Check whether the failure occurs in pure reduction/evaluation, short-circuit
   tuple/pattern matching, `Task` suspension/resumption, cancellation/cleanup
   unwinding, or platform host linkage.
3. Distinguish static elaboration bugs from runtime execution bugs by inspecting
   the elaborated core term when evaluation produces an unexpected value.

## Trace the runtime contracts

Inspect the exact sequence of observable events across suspension points:

- **Evaluation order**: Arguments (including effectful arguments in erased
  positions) evaluate once in source order; tuple pattern matching evaluates
  components lazily from left to right and reuses already-evaluated components
  across match arms.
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
3. Run `mise run test` and `mise run check`; if `../spore-spec` is present,
   re-run the Agda replay suite for affected task/platform scenarios.
