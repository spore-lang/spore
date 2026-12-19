# Spore (孢子)

**A dependently typed programming language with explicit purity boundaries, structured tasks, and platform-mediated I/O.**

Spore separates pure, total computation (`->`) from runtime effects (`~>`), verifies refinement conditions (`when`), dependent types, cubical paths (`~~`), identity proofs (`~=`), and termination before execution, and routes all host I/O through explicit Platform packages.

The normative language specification, formal proofs, and conformance suite live in [`spore-lang/spore-spec`](https://github.com/spore-lang/spore-spec). This repository owns the core standard library ([`stdlib/`](stdlib/README.md): [`builtin.sp`](stdlib/builtin.sp), [`os.sp`](stdlib/os.sp), [`task.sp`](stdlib/task.sp)) and the Rust conformance and Agda replay runners ([`tools/conformance/`](tools/conformance/README.md)).

> The legacy May-2026 bootstrap compiler is preserved at git tag `archive/bootstrap-v0`.

## Key Features

- **Purity as a first-class boundary** — `A -> B` is pure and total (eligible for type-level definitional reduction); `A ~> B` is runtime computation (mutable `Ref` cells, platform operations, general recursion); `A -[p]-> B` is purity-polymorphic.
- **Dependent types, refinements, and proofs** — non-cumulative universes (`Type@<u>`), `when (cond)` refinement evidence, `Id` (`~=`), cubical `Path` (`~~`), erased proof parameters/fields (`erased`), and structural/explicit `decreases` termination checking.
- **Structured tasks and cancellation** — `task { ... }` and `await` build pure task trees. The shared executor issues [one ticket per submission](examples/platform/README.md#implement-a-driver) and waits for cancellation and cleanup before it resumes a winner. [A staged plan](examples/plan.sp) uses `Task.request_then` to return a future task after cleanup.
- **Platform-mediated host boundary** — applications select a Platform in `spore.toml`, connect via a pure `connect(app)` adapter, and never invoke unverified native code directly.
- **Standalone capability opt-in** — single-file scripts stay isolated by default and require `--allow-file-read` to receive a read-only `os.FileRead` host capability.

## Install

### From source (`cargo`)

Requires Rust 1.95+.

```bash
cargo install --git https://github.com/spore-lang/spore spore --locked
```

### Via `uv`

Requires Python 3.13+.

```bash
uv tool install spore-lang
spore --version
```

## Quick Start

Check and run any standalone example in [`examples/`](examples/README.md):

```bash
cargo run --locked -p spore -- check --verbose examples/algebra.sp
cargo run --locked -p spore -- run examples/algebra.sp
```

Run a multi-file Platform console project ([`examples/platform/`](examples/platform/README.md)):

```bash
cargo run --locked -p spore -- check examples/platform/spore.toml
cargo run --locked -p spore -- run examples/platform/spore.toml -- "hello"
```

Scaffold a new project:

```bash
cargo run --locked -p spore -- new hello-app
cargo run --locked -p spore -- check hello-app/src/main.sp
cargo run --locked -p spore -- run hello-app/src/main.sp
```

For read-only directory inspection via `os.FileRead`:

```bash
cargo run --locked -p spore -- check examples/directory.sp
cargo run --locked -p spore -- run --allow-file-read examples/directory.sp
```

## Native compilation (experimental)

The compiler binary `sporec` is separate from the `spore` tool above. Build it
from this checkout on macOS or Linux with Rust 1.95 and a system `cc`:

```bash
cargo build --release --locked -p sporec-driver --bin sporec
target/release/sporec run examples/calendar.sp
target/release/sporec build examples/calendar.sp -o target/calendar
./target/calendar
```

Both executions print `146097`. `run` evaluates the checked program.
`build` lowers the same checked core to [scalar instructions](crates/sporec-codegen/src/aot/ir.rs),
emits machine code with Cranelift and calls `cc` to link a small, fixed
[entry point](crates/sporec-driver/src/entry.c) that prints the result.
The executable needs neither the Spore interpreter nor the sources. Choose a
new output path for each build; an existing file is never replaced.

The default scalar backend covers pure, first-order `Int`, `Bool` and `Unit` computations,
including sibling imports, direct calls, local bindings, scalar matches and
checked integer arithmetic. Executables require a zero-argument `main` or
static entry (with the usual `answer` fallback). Closures, general data
structures, runtime effects and Platform projects are not supported. No
unsupported program silently falls back to the interpreter.

Spore `Int` remains unbounded. After erasure, this backend rejects integer
constants outside the signed 64-bit range. An out-of-range intermediate result
fails at runtime, even if the final value would fit. Division keeps Spore's
nonnegative remainder rule. Use `run` or `build --managed` for arbitrary-precision computations.

`sporec build --object input.sp -o output.o` skips `cc` and also permits
explicit `Int` parameters. For `fn main(x: Int, y: Int) -> Int`, the host C
ABI is `int32_t spore_main(int64_t *out, int64_t x, int64_t y)`. Pass a writable
result slot. Status `0` means success (`Bool` uses 0/1 and `Unit` uses 0);
status `1` means arithmetic failure and the slot must be ignored. See the
[external caller test](crates/sporec-driver/tests/native.rs). This ABI is
experimental and targets the build machine, not a portable object format.

### Managed native programs

`--managed` compiles records, tuples, nested patterns, recursive functions,
lexical closures and mathematical integers. It emits Rust functions, not a
checked tree or a bytecode stream. `rustc` links those functions with the
small [`spore-rt`](crates/spore-rt) library; neither a compiler nor the
interpreter is required on the destination machine. It is a second native
backend, not an automatic fallback from the scalar ABI.

```bash
cargo build --release --locked -p sporec-driver -p spore-rt
target/release/sporec build --managed examples/calendar.sp -o target/days
./target/days
```

Use the same Rust toolchain for the release SDK and the application. Keep
`libspore_rt.rlib` and its `deps/` beside `sporec` or supply a trusted release
directory via `--runtime DIR`. Only the scalar backend exports `--object`.
Managed standalone programs take no arguments. They may use `Ref` and
`task.run` with a Spore driver (try [driver.sp](examples/driver.sp)). Strings support equality and
Unicode scalar traversal. List induction sees the original tail, including
when a byte list is backed by a shared slice. Natural numbers use compact
magnitudes; induction supplies each predecessor and its result. Tree
induction computes a subtree only when its hypothesis is called. Paths
compile to functions on coordinates. None of these execution rules change
definitional equality or permit a runtime axiom.

For a standalone result, the compiler derives constructor names and field
types from the checked entry signature. For example, [monad.sp](examples/monad.sp)
prints `Option[Int].Some` even when a generic function no longer carries
its type argument. Rendering does not re-run initializers or expose hidden
case indices as record fields. For recursive types, display rules follow
only the fields of the actual result, even if their type arguments change.

The [native observer](tools/conformance/README.md#observe-managed-native-programs)
compiles and runs each requested binding independently. The scalar ABI is
not used in this comparison. Unsupported programs are errors, not requests
to run the reference evaluator.

### Compiling Unix basic-cli projects

`sporec link` is the compiler side of a private build protocol, not a
package resolver. A compatible `spore build --native SDK` supplies a single
snapshot of the resolved sources, module identities and import maps on stdin.
It verifies the package origin and both directions of the ABI first. The SDK
checks those sources again, compiles the pure adapter and exported `run`, and
links the builder's trusted `libspore_batch.rlib` and `deps/` with the program.
No manifest selects a native library. Grants are a separate builder argument,
never a field in the snapshot. Without an explicit grant, file reads, terminal
access and command execution are denied. The builder and SDK must use the
same Rust toolchain; these Rust libraries are not a stable plugin ABI.

The interpreter and generated functions use [one task scheduler](crates/spore-rt/src/task.rs).
It issues a fresh ticket per submission, buffers replies during cleanup and
waits for losing branches to cancel and release before resuming a race. The
Unix CLI waits on a pending provider call with its original wake; child
processes and timers run concurrently. This synchronous entry is distinct
from the interpreter's externally stepped embedding API.

### Sharing native builds across checkouts

On macOS or Linux, point `sporec` at a trusted, local cache directory. The
cache is off by default. No daemon or Cargo wrapper is required. Use the
same release compiler and SDK in each checkout:

```bash
export SPORE_NATIVE_CACHE="$HOME/.cache/spore"
export SPORE_NATIVE_CACHE_REPORT=1
compiler="$PWD/target/release/sporec"
out=$(mktemp -d)
"$compiler" build --managed examples/monad.sp -o "$out/first"
"$compiler" build --managed examples/monad.sp -o "$out/second"
"$compiler" cache stats
```

Reports on stderr identify hits, misses and bypasses. Every build still
checks source, proofs and erasure. A scalar build reuses individual Cranelift
functions, resolves their relocations in the new object and still runs `cc`
unless you pass `--object`. Managed builds and `spore build --native SDK`
reuse an executable only for the same generated Rust (including project
grants), compiler, SDK and provider library inputs, and tool fingerprints.
The cache never supplies permissions or the result of running a program.

- Use an absolute path outside the source tree. `spore-native-v1/` must be
  private and owned by you. Use only trusted storage and tools: checksums
  detect corruption, not hostile writers. Concurrent writers coordinate by
  key. Each output is a separate file; existing outputs are never replaced.
- `SPORE_NATIVE_CACHE_MODE` is `read-write` by default. `read-only` allows
  hits without updating ages or storing misses. `off` bypasses the cache.
  If a cache lookup fails, the compiler builds normally.
- `SPORE_NATIVE_CACHE_BYTES` limits stored entry bytes (default 512 MiB).
  Writes trim the least recently used entries first. `sporec cache gc --dry-run`
  previews a smaller budget; `sporec cache gc` applies it. Both report JSON
  with the entry count and bytes before collection, budget, reclaimable bytes
  and bytes removed. Locks and filesystem overhead are not counted.
- Managed keys hash library candidates in `deps/` and probe `rustc`, `cc`
  and `ld`. Keep the toolchain and SDK stable during builds. Change
  `SPORE_NATIVE_CACHE_SALT` when changing other inputs such as system libraries
  or custom wrapper configuration. See the [fingerprint inputs](crates/sporec-driver/src/build/cache/key.rs).

## Workspace Architecture

| Crate | Role |
| --- | --- |
| [`crates/spore-rt`](crates/spore-rt) | Managed native values, closures, tail calls, and the shared task scheduler |
| [`crates/sporec-stdlib`](crates/sporec-stdlib) | Embeds core standard library [`stdlib/`](stdlib/README.md) (`builtin`, `os`, `task`) |
| [`crates/sporec-parser`](crates/sporec-parser) | Lexer, recursive-descent parser, operator precedence, AST |
| [`crates/sporec-typeck`](crates/sporec-typeck) | Elaborator, normalizer, universe/purity/termination/erasure/platform checker |
| [`crates/sporec-codegen`](crates/sporec-codegen) | Core evaluator, scalar native backend, resumable `Task` VM, `Ref` store, `Platform` runtime |
| [`crates/sporec-diagnostics`](crates/sporec-diagnostics) | Shared Diagnostic IR, Ariadne terminal renderer, JSON/LSP projections |
| [`crates/sporec-driver`](crates/sporec-driver) | Multi-file loader, package/platform driver, `sporec` binary, Rust embedding API |
| [`crates/spore`](crates/spore) | User-facing CLI (`check`, `run`, `new`, `watch`, `format`) |
| [`crates/spore-lsp`](crates/spore-lsp) | Language Server Protocol server |

## Examples

See [`examples/README.md`](examples/README.md) for the full standalone suite (`tick`, `products`, `tasks`, `driver`, `plan`, `counter`, `projection`, `paths`, `algebra`, `monad`, `directory`) and [`examples/platform/README.md`](examples/platform/README.md) for manifest-backed console and event-loop hosts.

The [memory and clock example](examples/services/src/main.sp) shares one request protocol across two services. Its [Rust host](crates/sporec-driver/examples/platform_resources.rs) rejects a saved handle after close and slot reuse, while transferring binary data through `List[os.Byte]`. Text conversion stays in the Spore library, which encodes UTF-8 over `Str.scalars`.

## Development

Tooling and quality gates are managed with [`mise.toml`](mise.toml) and [`prek.toml`](prek.toml):

```bash
mise install
mise run setup
mise run check
mise run test
```

See [`AGENTS.md`](AGENTS.md) for contributor guidelines and [`EVOLUTION.md`](EVOLUTION.md) for design evolution history.

## License

[MIT](LICENSE)
