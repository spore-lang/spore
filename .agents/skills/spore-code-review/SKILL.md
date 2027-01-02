---
name: spore-code-review
description: Review a Spore PR, commit range, or local diff for concrete regressions, soundness gaps, and costly structural mistakes. Use for requested reviews and audits.
---

# Spore Code Review

Keep reviews read-only unless the user asks for fixes.

## Follow the changed behavior

Identify the requested comparison. For a stack, compare each layer with
its immediate base. Separate pre-existing behavior from new regressions.

Read the diff and the affected contracts. Trace a changed assumption through
callers or across crates until you can establish or rule out its effect.
A local diagnostic change may end at the reported span. A change to erasure
can require following an effectful argument through both backends.

Select the invariants affected by the diff.

- Check **frontend** changes for UTF-8 byte spans, lexical binding,
  precedence and parse/format round trips.
- In the **type checker**, watch for lost neutral heads or spines, violated
  `open` boundaries, defaulted universes or implicit arguments, and disagreement
  between reduction and execution. Consult `spore-spec` for disputed rules.
- In the **runtime**, check strict evaluation order, cleanup before continuation
  in `Bracket`, `Race` and `All`, stale wakes and per-instance host isolation.
- For **caches or duplicated state**, identify who maintains the invariant
  and how copies could diverge. Explain the concrete cost or failure before
  recommending removal.
- Check whether **tests** expose a plausible wrong result at a reachable
  entry point.

## Resolve uncertainty

Try to disprove a suspected defect using caller guards, existing tests and
results for the reviewed revision. A clear code path can establish a finding.
When behavior remains uncertain, use the smallest reproducer or focused test
that could change the verdict. When a diff alters multi-dimensional policy rules,
stateful lifecycles, or exact layout/interval math in host crates, consider
using `spore-verify` as a contract-first differential oracle alongside focused
tests. Reserve a full run for a specific unresolved
risk or an explicit request. Report pending CI separately from review findings.

## Report findings

Lead with confirmed findings in severity order. Give the changed `path:line`,
reachable trigger, violated contract, mechanism, consequence and repair direction.

| Priority | Impact |
| --- | --- |
| P0 | Unsoundness, panic or undefined behavior on valid input, corruption, broken release or security boundary |
| P1 | Serious defect on a common compiler, runtime or CLI path |
| P2 | Bounded correctness, diagnostic or edge-case defect |
| P3 | Smaller concrete defect or demonstrated maintenance hazard |

Separate open questions and optional simplifications. If no defects are
confirmed, say so. Identify the reviewed range and any material gaps.
