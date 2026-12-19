---
name: spore-compiler-change
description: Implement or refactor Spore lexer, parser, formatter, type checker, elaborator, diagnostics, or LSP behavior. Use when changing language frontend, static analysis, formatting, or editor queries; not for runtime task/platform debugging or pure CI updates.
---

# Spore Compiler Change

Make targeted, contract-preserving changes across compiler crates without
duplicating syntax or semantic ownership.

## Respect crate ownership

Before editing, locate the single owner for the behavior:

- `crates/sporec-parser`: lexing, syntax trees, operator/attribute parsing, and
  idempotent source formatting.
- `crates/sporec-stdlib`: bundled stdlib module registry and source loading.
- `crates/sporec-typeck`: name resolution, elaboration, conversion/reduction,
  universe levels, purity, refinements, coverage, positivity, termination,
  erasure, and platform contract validation.
- `crates/sporec-diagnostics`: UTF-8 spans, structured diagnostics, and terminal
  or JSON rendering.
- `crates/sporec-driver`: multi-file/package assembly and compiler pipeline entry
  points.
- `crates/spore-lsp`: editor protocol queries built on top of `sporec-parser`,
  `sporec-driver`, and `sporec-diagnostics` without re-implementing grammar or
  type rules.

## Guard high-risk compiler invariants

- **Parsing and formatting**: Keep spans accurate for multi-byte UTF-8 and block
  strings (`"""`). Every formatter change needs round-trip idempotence tests
  (`parse(fmt(src)) == parse(src)` and `fmt(fmt(src)) == fmt(src)`).
- **Elaboration and conversion**: Preserve transparent heads when reducing
  neutral applications; do not silently default unresolved universe levels; keep
  implicit parameter inference aligned with declared inference sources.
- **Purity, refinements, and termination**: Reject unproved divergence or
  runtime-only primitives under pure arrows (`->`); require explicit evidence
  for refined types (such as nonzero divisors); preserve structural decrease
  checks across receivers and mutual recursion.
- **Erasure**: Verify erased parameters and fields cannot influence runtime
  branching or return values while still evaluating effectful arguments in
  source order.
- **Diagnostics and CLI**: Preserve stable diagnostic codes and accurate file
  paths across multi-file inputs.

## Verify changes

1. Add focused regression tests covering both accepted programs and rejected
   programs asserting the expected diagnostic code.
2. Run targeted crate tests during iteration (`cargo test -p <crate> --locked`),
   then run `mise run msrv`, `mise run test`, and `mise run check` before
   handing off.
3. If the change alters user-visible syntax, CLI flags, or error codes, check
   whether `README.md`, `skills/`, or `spore-spec` observer output also need
   updating.
