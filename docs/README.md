# Contributing to the Spore compiler

Use the [user guides](https://docs.spore-lang.dev/getting-started/) if you want to write Spore. This guide is for changing the compiler. Read the [repository instructions](../AGENTS.md) before editing. The examples below use the toolchain in [rust-toolchain.toml](../rust-toolchain.toml) and run from the repository root.

## Follow a program through the compiler

Start with [grow.sp](../examples/grow.sp). Use Cargo so you run the code in this checkout rather than an installed release. Disable the local caches for this trace so a previous success cannot skip the code you are inspecting.

```sh
SPORE_CACHE=off cargo run --locked -p spore -- check examples/grow.sp
SPORE_CACHE=off cargo run --locked -p spore -- run --interpret examples/grow.sp
SPORE_CACHE=off cargo run --locked -p spore -- run examples/grow.sp
```

The first command checks the program without calling `main`. Both runs should produce `42`.

1. **Resolve the input.** The [CLI](../crates/spore/src/main.rs) dispatches `check` to [exec_check](../crates/spore/src/exec/check.rs). For this standalone file, `check_input` calls `ParsedFiles::read`. Projects and scripts instead go through [target resolution](../crates/spore/src/target.rs) to account for dependencies and the selected platform.
2. **Parse and check.** The [driver](../crates/sporec-driver/src/check.rs) keeps the source snapshot alongside the [parser](../crates/sporec-parser/src/lib.rs) output. The [type checker](../crates/sporec-typeck/src/lib.rs) checks the declarations, including the proof of `grows_by_one`. A successful `CheckedFiles` holds a [Core image](../crates/sporec-typeck/src/core.rs), signatures and source locations.
3. **Report or execute.** The [driver's CLI adapter](../crates/sporec-driver/src/cli.rs) reports diagnostics. For [run](../crates/spore/src/exec/run.rs), the [interpreter](../crates/sporec-interp/src/lib.rs) and [native backend](../crates/sporec-codegen/src/aot/mod.rs) share [execution contracts](../crates/sporec-exec/src/lib.rs). The [build driver](../crates/sporec-driver/src/build.rs) packages native programs with the [runtime](../crates/spore-rt/).

To follow a failure instead, copy the example to a scratch directory and change only the first function to return `n + 2`. Run the first command on the copy with `--json` after `check`. The error points at the proof, even though you edited the implementation. Compare the expected and actual types before changing a diagnostic or a test.

## Choose a focused check

| Symptom | Start here | Run from the repository root |
| --- | --- | --- |
| Parsing or formatting changes the program | [Parser and formatter](../crates/sporec-parser/src/) | `cargo test --locked -p sporec-parser` |
| A valid proof fails, or an invalid one passes | [Language cases](../crates/sporec-driver/tests/language/) | `cargo test --locked -p sporec-driver --test language` |
| Diagnostics change after an editor update | [Language server](../crates/spore-lsp/src/server.rs) and [hole reports](hole-report.md) | `cargo test --locked -p spore-lsp` |
| A host binding or capability is missing | [Platform contracts](../crates/sporec-driver/src/platform/) and [write-cli](../examples/write-cli/) | `cargo test --locked -p spore --test extern_provider` |
| Native execution disagrees with the interpreter | [Native tests](../crates/spore/tests/native.rs) and [runtime debugging](../.agents/skills/spore-runtime-debug/SKILL.md) | `cargo test --locked -p spore --test native` |

For full checks, follow the [workspace tasks](../mise.toml) and [pre-push guide](../.agents/skills/spore-pre-push-checks/SKILL.md). For performance claims, use the [benchmark methodology](benchmarks.md) and report the baseline. A faster cached run alone doesn't establish a faster compiler.

## Where a change belongs

- **Language rules, expected results and proofs:** [spore-spec](https://github.com/spore-lang/spore-spec). Investigate disagreements with the [conformance runners](../tools/conformance/README.md) using a trusted checkout. See [what is verified](verification.md) before interpreting a result.
- **Compiler behavior and bundled API:** update the implementation and relevant [examples](../examples/README.md) here. Edit library documentation and translations in [stdlib](../stdlib/). Check them with `cargo run --locked -p spore -- doc --check`.
- **Installation, tutorials and online reference:** [website repository](https://github.com/spore-lang/spore-lang.dev/tree/main/apps/docs). Use published tags for runnable examples and regenerate the online API from the corresponding release, not a development build.
- **Distribution:** follow the [release procedure](release.md) for archives, packages and installation checks.
