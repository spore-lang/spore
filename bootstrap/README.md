# Bootstrapping Spore

The [Spore interpreter](interp/src/eval.sp) evaluates a subset of checked Core.
It is a library, not a new CLI mode. The Rust compiler still parses and checks
source, and compiles the interpreter itself to native code. This is neither a
self-hosted compiler nor a JIT.

## Try a binding

From the repository root, use a CLI built from the same checkout:

```bash
cargo run --locked -p spore -- test bootstrap/interp/src/eval.sp
cargo build --locked -p sporec-driver --example observe --example observe_native --example observe_spore
request='{"stage":"dynamic","source":"fn sub(x: Int) -> (Int -> Int) { y => x - y } static answer = sub(50)(8);","bindings":["answer"]}'
for observer in observe_native observe observe_spore; do
    printf '%s\n' "$request" | "target/debug/examples/$observer"
done
```

Each reply should contain `"values":{"answer":"42"}`. The request contains
no expected value or type. The three paths are:

| Backend | Observer | What executes |
| --- | --- | --- |
| `native` | `observe_native` | Native code for the requested binding |
| `interp-rust` | `observe` | The [Rust interpreter](../crates/sporec-interp) |
| `interp-spore` | `observe_spore` | Native code for the Spore interpreter with the binding as data |

`cargo test --locked -p sporec-driver --example observe_spore` compares the
three backends on the same checked image. Keep the Rust interpreter and the
[Agda replay](../tools/conformance/README.md) as separate checks: a compiler
bug can affect both native code and the compiled Spore interpreter.

## What crosses the boundary

The [adapter](../crates/sporec-driver/examples/observe_spore.rs) projects a
binding and its reachable definitions into a list of [terms](interp/src/core.sp).
Address zero is the entry. References are numeric addresses and binder keys;
no source identifiers, host grants or Rust pointers are embedded. For each
binding the adapter builds a fresh module containing only these constructors
and literals as input to `eval.observe`. The generated module is checked
before native compilation. The table and the tagged result tuple are private
to this experiment, not a file format or a stable Core ABI.

The interpreter handles integers of arbitrary precision, Booleans, selected
integer primitives, locals, globals, strict lets, closures, calls and two-way
Boolean matches without guards. It evaluates arguments left to right in the
caller and enters the function body in the captured environment. `unary_capture`
proves this last transition for a one-argument closure. It does not prove the
adapter or compiler correct.

The observer reports unsupported bindings separately in `unsupported` (for
example strings, general records, polymorphism, erased arguments, tasks and
host operations). It never substitutes another backend's value. The graph is
limited to 128 terms and execution to 4,096 machine transitions per binding.
These limits and invalid states produce binding errors. A transition may
traverse lists or perform arbitrary-precision arithmetic; this is not a CPU or
memory limit.
