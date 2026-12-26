---
name: spore-compiler-change
description: Implement or refactor Spore compiler, native codegen, diagnostics, CLI, or LSP crates inside the `spore` repository. Use when changing compiler or editor implementation code; not for spec-alignment/conformance triage (use `spore-spec-sync`), runtime execution debugging (use `spore-runtime-debug`), or pure CI updates.
---

# Spore Compiler Change

Make targeted, contract-preserving changes across compiler crates without
duplicating syntax or semantic ownership.

## Respect crate ownership

Before editing, inspect the workspace `Cargo.toml` and crate manifests to
locate the single owner for the behavior, keeping these responsibilities
separate:

- **Frontend and formatting**: lexing, syntax trees, operator/attribute
  parsing, and idempotent source formatting.
- **Bundled standard library**: core library registry and source loading.
- **Static analysis and elaboration**: name resolution, elaboration,
  conversion/reduction, module opacity (`pub` vs. `open`), member namespaces,
  universe levels, purity, refinements, coverage, positivity, termination,
  erasure, and platform contract validation.
- **Diagnostics**: UTF-8 spans, structured diagnostics, and terminal/JSON
  rendering.
- **Execution and backends**: shared execution contracts, reference
  interpreter, native lowering and managed/scalar runtime, and platform host
  providers.
- **Driver, CLI, and LSP**: multi-file/package assembly, user-facing binaries,
  and editor protocol queries built on top of the parser, driver, and
  diagnostics without re-implementing grammar or type rules.

## Guard high-risk compiler invariants

- **Parsing and formatting**: Keep spans accurate for multi-byte UTF-8 and block
  strings (`"""`). Every formatter change needs round-trip idempotence tests
  (`parse(fmt(src)) == parse(src)` and `fmt(fmt(src)) == fmt(src)`).
- **Elaboration, opacity, and conversion**: Preserve transparent heads when
  reducing neutral applications; fail closed on cross-module unfolding unless
  the target (and every unfolding step) is `open` and thread module scope and
  specialized terms through all post-elaboration passes (variance, positivity,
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
   then run the repository validation tasks defined in `mise.toml` (`msrv`,
   `test`, and `check`) before handing off.
3. If the change alters user-visible syntax, CLI flags, or diagnostic codes,
   check whether top-level user documentation, user-facing skills under
   `skills/`, or `spore-spec` observer output also need updating.
