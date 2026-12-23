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

The [build script](interp/build.rs) checks and compiles `eval.interpret` for the
host when Cargo builds the observer. The observer links that code once. Each
request still goes through the Rust parser and checker. Each supported binding
runs in a fresh runtime with its own budget, without compiling guest code or
starting another process. The installed CLI does not link this interpreter.

The [adapter](interp/src/lib.rs) projects reachable [terms](interp/src/core.sp)
into an immutable `Array[core.Term]`. Address zero is the entry. The guest
supplies constructors, literal values, numeric addresses and binder keys, not
source identifiers, host grants or Rust pointers. The table and tagged result
are private to this experiment, not a file format or a stable Core ABI.
`eval.observe` accepts a list for Spore callers and builds the same dense index
with `Array.from_list` on the native backend.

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
Each instruction fetch and each return to a nonempty continuation costs one
step. A final value needs no extra step. `run` and `resume` pass control by
tail call instead of allocating an intermediate state for each transition.
Invalid states and exhausted budgets are distinct binding errors. A step may
traverse an environment or perform arbitrary-precision arithmetic; this is not
a CPU or memory limit.
