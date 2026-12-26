---
name: spore-code-review
description: Review Spore compiler PRs, commit ranges, or working-tree changes for reachable correctness defects, soundness gaps, and costly structural mistakes. Use for requested code reviews or pre-submit audits, not routine implementation, formatting, or commit drafting.
---

# Spore Code Review

Produce evidence-backed findings on both runtime/type-checking correctness and
structural cost. Review is read-only unless fixes were explicitly requested.

## Establish the comparison

1. Resolve exact base, head, and local changes (`git status`, commit range, or
   PR diff). Separate pre-existing behavior from regressions introduced by this
   change. State any scope or verification limit up front.
2. Check the diff against the stated PR purpose. Flag unrelated refactors,
   speculative helpers, or drive-by CI edits for separate delivery while
   keeping required tests and doc updates together with the behavior they
   support.
3. Inspect the affected contracts from the repository root (`AGENTS.md`,
   `EVOLUTION.md`, `mise.toml`, and—when language semantics or stdlib
   interfaces are touched—a local `spore-spec` checkout if available) rather
   than guessing.

## Trace invariants and ownership

Read complete changed functions, their callers, and the full compilation or
execution path across crates:

- **Frontend and formatting**: Verify spans stay valid UTF-8 byte offsets,
  precedence/overload resolution matches lexical bindings, and formatter changes
  remain idempotent under round-trip parsing.
- **Elaboration and type checking**: Check that definitional reduction agrees
  with runtime evaluation, neutral terms keep transparent heads/spines intact,
  cross-module unfolding respects `open` boundaries, universe levels and
  implicit inference sources are not silently defaulted, and erased parameters
  do not drop evaluation of effectful arguments.
- **Runtime, tasks, and platforms**: Trace submission order, strict tuple
  construction before matching, `Bracket`/`Race`/`All` cancellation and
  cleanup-before-continuation guarantees, stale wakes or reused ticket
  identities, and per-instance host state isolation.
- **Deletion test for new structure**: For every new helper, abstraction layer,
  cache, or shadow copy (such as duplicating stdlib sources or grammar tables),
  ask what concrete invariant or behavior breaks if it is removed. Trace
  competing sources of truth to their synchronization and failure cost.
- **Test quality**: Confirm new tests execute through reachable entry points and
  reject a plausible wrong implementation rather than mirroring private internals
  or asserting only formatted text.

## Admit and report findings

Before reporting a defect, verify a reachable trigger, violated contract,
mechanism, and practical impact. Try to disprove it by checking upstream guards,
caller invariants, and existing tests.

Report findings ordered by severity:

- **P0**: Soundness break, panic/UB on valid input, data/state corruption, or
  broken release/security boundary.
- **P1**: Serious defect on common compiler, runtime, or CLI paths.
- **P2**: Bounded correctness, diagnostic, or edge-case defect.
- **P3**: Smaller concrete defect or clear maintainability hazard with a passed
  deletion test.

Give exact `path:line` references, trigger, mechanism, consequence, and repair
direction. Keep scope feedback, optional simplifications, and unrun checks
separate from confirmed defects. If no defects are confirmed, state that clearly
along with the reviewed revision range and verification limits.
