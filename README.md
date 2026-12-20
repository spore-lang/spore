# Spore (孢子)

**English** · [简体中文](README.zh-CN.md) · [Website](https://spore-lang.dev/) · [Examples](examples/README.md) · [Specification](https://github.com/spore-lang/spore-spec)

**In Spore, you write programs, specifications, and proofs in one dependently typed language.**

What should stay true when a teammate or a coding agent rewrites a function? Spore lets you put that requirement in a signature, leave a hole for the implementation, and have the compiler check the proof when you fill it in.

> **Research preview.** The language and tools are experimental. Use the compiler from this checkout. [What is verified?](docs/verification.md)

## A character split across two reads

The first character in Spore’s Chinese name, 孢子, takes three UTF-8 bytes: `E5 AD A2`. Suppose a read ends after `E5 AD` and the next starts with `A2`. Does the decoder reach the same state as if it had read all three bytes at once?

Our [streaming decoder](examples/formats/text/src/utf8.sp) answers that question for **every starting state and every pair of byte sequences**:

```spore
pub fn chunks(state: Decoder, a: List[os.Byte], b: List[os.Byte]) -> (
    feed(state, List.append[os.Byte](a, b)) ~= feed(feed(state, a), b)
) { List.fold_left_append[os.Byte, Decoder](step, state, a, b) }
```

`chunks` is an ordinary Spore function. Its return type states the equality, and its body proves it using a [standard library theorem](stdlib/builtin.sp) about folding over lists. The Spore compiler checks the proof without an external proof assistant.

The proof rules out a change in behavior caused by the split. A decoder that consistently accepts the wrong bytes could still satisfy this law.

With Rust 1.95 or later, check the proof and run the [format library tests](examples/formats/README.md) from source:

```sh
git clone https://github.com/spore-lang/spore.git
cd spore
cargo run --locked -p spore -- check examples/formats/text/src/utf8.sp
cargo test --locked -p sporec-driver --example formats
```

## Try breaking a proof

In [grow.sp](examples/grow.sp), the first signature says that `grow` returns an integer. The second says **which** integer.

```spore
fn grow(n: Int) -> Int { n + 1 }

fn grows_by_one(n: Int) -> (grow(n) ~= n + 1) { refl(n + 1) }

fn main() -> Int { grow(41) }
```

```sh
cargo run --locked -p spore -- run examples/grow.sp
```

The program prints `42`. The proof works for any `n`: unfolding `grow(n)` leaves `n + 1` on both sides, so reflexivity (`refl`) suffices. Change **only the body of `grow`** and rerun the command:

| Body | What happens |
| --- | --- |
| `@{}` | `unsolved_hole`: the implementation is unfinished. |
| `n + 2` | `type_mismatch`: the result is still an integer, but the proof fails. |
| `n + 1` | The proof checks and the program prints `42`. |

To try this with a coding agent, leave `@{}` in `grow`, give the agent the [Spore skill](skills/spore/SKILL.md#fill-a-hole-under-a-fixed-specification) and ask:

> Fill only the hole in `examples/grow.sp`. Keep the signatures and proof unchanged. Run `cargo run --locked -p spore -- check examples/grow.sp` and show me the diff.

Review the diff. The compiler checks the property you wrote. It cannot tell if someone [weakened the property](docs/verification.md#what-if-the-specification-is-wrong) to make a change pass.

## More experiments

- **Cancel an operation that just finished.** In [a race against a timeout](examples/README.md#cancel-an-acquisition), the timeout wins twice. One run needs no cleanup; in the other the host has already opened a resource. Run `cargo run --locked -p spore -- run examples/cancellation.sp` to see both traces.
- **Erase a proof without losing the check.** [Change one branch of `Option`'s `chain`](examples/README.md#check-the-laws-of-a-family) to discard a value. The result type still fits, but the left identity law fails. Spore checks `erased` proof fields before dropping them at runtime.
- **Try to reuse a closed handle.** A [buffer and clock service](examples/platform/README.md#combine-a-buffer-service-and-a-clock) reuses a slot. The host rejects the old handle even though its slot number is valid again.

On Unix, run `cargo run --locked -p spore-batch --example report` to combine a subprocess with two CPU jobs. The [batch host](examples/batch/README.md) grants one tool per instance. The program uses a [finite stream consumer](examples/streams/src/stream.sp) and returns `30`.

[Run four applications](examples/applications.md): compare SemVer releases, locate invalid UTF-8, run checks in parallel with Sprout, or inspect a proof that compiling an expression to stack instructions preserves its value.

## How Spore works

- **Types can depend on values.** A refinement like `Int.NonZero` uses `when` to require evidence before division. Express equality with `~=`, or use [cubical paths](examples/paths.sp) (`~~`) to describe how two endpoints are connected.
- **Purity is visible in signatures.** `->` marks pure, total functions that can compute inside types. `~>` permits mutation, host calls and general recursion. A [higher-order function](examples/tick.sp) can inherit a callback's purity with `-[p]->`.
- **Tasks describe work before it runs.** `task { ... }` and `await` build a pure task tree. At runtime, `task.run` coordinates requests, cancellation and cleanup with a [driver](examples/platform/README.md#implement-a-driver). A [Platform](examples/platform/README.md) supplies the application's I/O operations.

## Install and explore

The commands above need no global installation. To install the CLI from the same checkout:

```sh
cargo install --path crates/spore --locked
spore check --verbose examples/algebra.sp
spore run examples/platform/spore.toml -- hello
spore doc List.fold_left_append
spore doc -f html -o stdlib.html
```

This checkout ships three [standard library](stdlib/) modules. `builtin` is preloaded. Use `import os;` for byte paths and directories, or `import task;` for tasks and cleanup. [Directory access](examples/README.md#read-directory-metadata) requires an explicit `--allow-file-read` grant on Unix. `basic-cli` is a separate platform package.

**All three modules are experimental.** Public names and signatures may change without a deprecation period. Pin the compiler revision with its bundled library. `spore doc -f json` lists the public API offline, including any deprecation notes. Add `-l zh-Hans` for Simplified Chinese. [PyPI 0.0.3](https://pypi.org/project/spore-lang/0.0.3/) predates this language revision.

`spore check`, `spore test` and `spore run` accept a project directory or default to the current project. Checking and testing do not require a host. `spore test` runs pure `fn test_*() -> Bool` functions in the application or selected file without invoking `main`. It fails if no tests are found, a signature is invalid or a test returns `false`.

### Create a Unix project

The template pins [basic-cli](https://github.com/spore-lang/basic-cli) to a specific commit. The first `fetch` needs Git and network access. After that, `check`, `test`, `run` and `build` use the [local Git cache](examples/platform/README.md#package-sources) without downloading packages.

```sh
spore new hello-app
spore fetch hello-app
spore check hello-app
spore test hello-app
spore run hello-app
spore build hello-app
./target/hello-app
```

### Build for the current machine

```sh
spore build examples/exprc.sp -o target/exprc
target/exprc
spore build examples/platform -o target/echo
target/echo hello
```

`spore build` checks the entry point and host interface without running the program. By default, it bundles the checked program, interpreter and built-in providers in one executable. The interpreter still runs the application. Without `-o`, it writes `target/<name>`. Rebuilding can replace a previous bundle, not an unrelated file.

Standalone bundles have no host capabilities. Project bundles apply the [selected permissions](examples/platform/README.md#run-a-unix-basic-cli-application) to each launch's arguments. Never grant execution for untrusted arguments. The checksum detects corruption, not tampering. On macOS, `/usr/bin/codesign` signs and verifies a single-architecture 64-bit executable ad hoc; release signing and notarization remain separate.

For machine code, `spore build --native SDK` supports standalone scripts and Unix basic-cli projects. Choose a [trusted SDK and matching Rust toolchain](examples/applications.md#build-machine-code) yourself, not a path supplied by an application. Use a fresh output path. If native compilation fails, Spore does not fall back to a bundle.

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

## Verification and open questions

You don’t need Agda to write, check, or run Spore programs. `spore check` verifies proofs directly in your `.sp` files.

Language designers use [Agda](https://github.com/spore-lang/spore-spec/tree/main/proofs) to model Spore’s core calculus and runtime semantics and prove properties of those models. The [conformance suite](https://github.com/spore-lang/spore-spec/tree/main/spec/conformance) compares [compiler observations](tools/conformance/README.md) with the specification. There is no end-to-end proof of the Rust compiler or runtime.

Two questions we are exploring:

- What context should a hole expose so that a person or an agent can fill it without changing the specification?
- How can we show that the executor follows the cancellation model for arbitrary nested races, including replies that arrive during cleanup?

See [verification results and assumptions](docs/verification.md). If a check surprises you, [share a small reproducer](https://github.com/spore-lang/spore/issues) with the command, revision and expected result. Report security issues [privately](SECURITY.md).

## Development

This repository contains the [compiler](crates/sporec-driver), [CLI](crates/spore), [language server](crates/spore-lsp) and [standard library](stdlib/). The [language specification](https://github.com/spore-lang/spore-spec) lives separately. The original bootstrap compiler is archived at `archive/bootstrap-v0`.

```sh
mise install
mise run setup
mise run check
mise run test
```

[Contributor guide](AGENTS.md) · [Design history](EVOLUTION.md) · [MIT license](LICENSE)
