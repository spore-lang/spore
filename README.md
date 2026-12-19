# Spore (孢子)

**Spore is an experimental dependently typed language for specifying what a program should do before writing its implementation.**

When you hand a function to a teammate or a coding agent, what should they be free to change? In Spore you can leave the implementation open and give the compiler a property to check.

## Try the research preview

Both `n + 1` and `n + 2` fit the signature of `grow`. In [grow.sp](examples/grow.sp), the second function states and proves which result we want:

```spore
fn grow(n: Int) -> Int { n + 1 }

fn grows_by_one(n: Int) -> (grow(n) ~= n + 1) { refl(n + 1) }
```

With Rust 1.95 or later, run the compiler and examples from the same checkout. No global install is needed.

```sh
git clone https://github.com/spore-lang/spore.git
cd spore
cargo run --locked -p spore -- run examples/grow.sp
```

The program prints `42` for `grow(41)`. The proof covers **every** integer: unfolding `grow(n)` leaves `n + 1` on both sides, so reflexivity (`refl`) suffices.

Now change **only the body of `grow`** and rerun the command:

| Body | Result |
| --- | --- |
| `@{}` | `unsolved_hole` — an explicit hole marks unfinished work. |
| `n + 2` | `type_mismatch` — the function still returns an integer, but the proof no longer checks. |
| `n + 1` | `42` — the proof checks and the program runs. |

To try this with a coding agent, leave `@{}` in `grow` and give it the [Spore skill](skills/spore/SKILL.md#fill-a-hole-under-a-fixed-specification) and this task:

> Fill only the hole in `examples/grow.sp`. Keep the signatures and proof unchanged. Run `cargo run --locked -p spore -- check examples/grow.sp` and show me the diff.

Review the property as well as the code. A successful check can [answer the wrong question](docs/verification.md#what-if-the-specification-is-wrong).

## Two more experiments

- **Can a function discard a value and still have the right type?** [Change one branch](examples/README.md#check-the-laws-of-a-family) of `Option`'s `chain` to always return `None`. The return type still fits, but the compiler rejects the identity law before erasing the proof.
- **Who closes a resource if a timeout wins?** [Run the same race twice](examples/README.md#cancel-an-acquisition). The host reports whether the open request took effect. Only one run needs cleanup.

[What is verified?](docs/verification.md) separates what the compiler checks, what the conformance suite observes and what the Agda models prove.

## Key Features

- **Pure and runtime functions.** `A -> B` is pure and total. `A ~> B` permits mutation, host operations and general recursion. [A callback](examples/tick.sp) can determine the purity of `A -[p]-> B`.
- **Dependent types.** Refine a type with `when`, state an equality with `~=`, or construct a [path](examples/paths.sp) with `~~`. [Erased fields](examples/algebra.sp) carry checked proofs without occupying runtime slots.
- **Structured tasks.** `task { ... }` and `await` build pure task trees. A [driver](examples/platform/README.md#implement-a-driver) handles requests at runtime. A [staged plan](examples/plan.sp) returns a new task after cleanup.
- **Explicit I/O.** Projects select a Platform in `spore.toml`. Standalone scripts need `--allow-file-read` to receive the read-only `os.FileRead` capability.

## Install

To put the CLI on your `PATH` from the checkout above:

```sh
cargo install --path crates/spore --locked
```

The [PyPI package](https://pypi.org/project/spore-lang/0.0.3/) at `0.0.3` predates this language revision. The legacy bootstrap compiler is archived at `archive/bootstrap-v0`.

## Quick Start

Inspect the inferred signatures and run a [standalone program](examples/README.md):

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

## Standard library reference

`spore doc` lists the bundled modules. Look up a full name or a unique suffix, or build a searchable, self-contained HTML manual. No checkout, Python, Node.js or network is needed.

```bash
spore doc Id.inductor
spore doc builtin.symm -l zh-Hans
spore doc os.Path -f json
spore doc -f html -o stdlib.html
```

Use `builtin.Path` or `os.Path` to disambiguate `Path`. In the manual, press `/` to search and Enter to open the first result. See the [reference guide](stdlib/README.md#查阅目录) for working-tree checks, [translation review](stdlib/translations.md) and opt-in verification against a trusted specification checkout.

## Workspace Architecture

[`spore-spec`](https://github.com/spore-lang/spore-spec) owns the language specification, proofs and conformance cases. This repository contains the compiler, [standard library](stdlib/README.md) and [conformance runners](tools/conformance/README.md).

| Crate | Role |
| --- | --- |
| [`crates/sporec-stdlib`](crates/sporec-stdlib) | Embeds core standard library [`stdlib/`](stdlib/README.md) (`builtin`, `os`, `task`) |
| [`crates/sporec-parser`](crates/sporec-parser) | Lexer, recursive-descent parser, operator precedence, AST |
| [`crates/sporec-typeck`](crates/sporec-typeck) | Elaborator, normalizer, universe/purity/termination/erasure/platform checker |
| [`crates/sporec-codegen`](crates/sporec-codegen) | Core evaluator, resumable `Task` VM, `Ref` store, `Platform` runtime |
| [`crates/sporec-diagnostics`](crates/sporec-diagnostics) | Shared Diagnostic IR, Ariadne terminal renderer, JSON/LSP projections |
| [`crates/sporec-driver`](crates/sporec-driver) | Multi-file loader, package/platform driver, `sporec` binary, Rust embedding API |
| [`crates/spore`](crates/spore) | User-facing CLI (`check`, `run`, `doc`, `new`, `watch`, `format`) |
| [`crates/spore-lsp`](crates/spore-lsp) | Language Server Protocol server |

## Examples

See [standalone examples](examples/README.md) and [Platform projects](examples/platform/README.md) for more programs and their expected results.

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
