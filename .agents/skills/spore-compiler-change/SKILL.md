---
name: spore-compiler-change
description: Implement or refactor Spore lexer, parser, formatter, type checker, elaborator, native codegen, diagnostics, CLI, or LSP crates inside the `spore` repository. Use when changing compiler or editor implementation code; not for spec-alignment/conformance triage (use `spore-spec-sync`), runtime execution debugging (use `spore-runtime-debug`), or pure CI updates.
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
  module opacity (`pub` vs. `open`), member namespaces, universe levels, purity,
  refinements, coverage, positivity, termination, erasure, and platform
  contract validation.
- `crates/sporec-diagnostics`: UTF-8 spans, structured diagnostics, and terminal
  or JSON rendering.
- `crates/sporec-exec`: shared execution contracts, task/cleanup state machine
  invariants, and platform runtime interfaces.
- `crates/sporec-interp`: reference Rust evaluator implementing `sporec-exec`.
- `crates/sporec-codegen` and `crates/spore-rt`: Cranelift native lowering,
  prelinked managed runtime, and experimental scalar object backend.
- `crates/spore-batch`: Unix CLI / batch platform providers (`basic-cli` host).
- `crates/sporec-driver`: multi-file/package assembly, manifest/lockfile
  resolution, and compiler pipeline entry points.
- `crates/spore`: user-facing CLI binaries (`spore`, `sp`, `spx`, `sporec`, `spc`).
- `crates/spore-lsp`: editor protocol queries built on top of `sporec-parser`,
  `sporec-driver`, and `sporec-diagnostics` without re-implementing grammar or
  type rules.

## Guard high-risk compiler invariants

- **Parsing and formatting**: Keep spans accurate for multi-byte UTF-8 and block
  strings (`"""`). Every formatter change needs round-trip idempotence tests
  (`parse(fmt(src)) == parse(src)` and `fmt(fmt(src)) == fmt(src)`).
- **Elaboration, opacity, and conversion**: Preserve transparent heads when
  reducing neutral applications; fail closed on cross-module unfolding unless
  the target (and every unfolding step) is `open` and thread module scope and
  `Specialized` terms through all post-elaboration passes (variance, positivity,
  termination, Kan, inferability, universe checks); keep type-owned vs.
  instance-owned member namespaces distinct; do not silently default unresolved
  universe levels; keep implicit parameter inference aligned with declared
  inference sources.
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
3. If the change alters user-visible syntax, CLI flags, or diagnostic codes,
   check whether `README.md`, `README.zh-CN.md`, **both** user skills
   (`skills/spore/` and `skills/spore-verify/`), or `spore-spec` observer output
   also need updating.
