# Spore (孢子)

**English** · [简体中文](README.zh-CN.md) · [Website](https://spore-lang.dev/) · [Playground](https://spore-lang.dev/playground/) · [Documentation](https://docs.spore-lang.dev/getting-started/) · [Compare](https://spore-lang.dev/compare/) · [Examples](examples/README.md) · [Specification](https://github.com/spore-lang/spore-spec) · [Discussions](https://github.com/spore-lang/spore/discussions)

**Spore is a dependently typed programming language. You write programs, specifications and proofs in the same language.**

## Why Spore?

A function that adds two instead of one still returns an integer. To catch that change when you or a coding agent rewrite the function, state the intended result in a second function’s return type. The compiler checks the proof.

```spore
fn grow(n: Int) -> Int { n + 1 }

fn grows_by_one(n: Int) -> (grow(n) ~= n + 1) { refl(n + 1) }

fn main() -> Int { grow(41) }
```

Running this program gives one answer: `42`. Checking `grows_by_one` proves that `grow(n)` equals `n + 1` for **every integer**. Unfolding `grow` gives the same expression on both sides, so `refl` proves the equality.

## Quick start

Spore is a **research preview** for Apple Silicon Macs and Linux on x86_64 or ARM64. The [official installer](https://spore-lang.dev/install.sh) installs the CLI and language server in `~/.local/bin`. You don't need Rust or Agda. Want to try Spore in your browser first (including from Windows or Intel Macs)? Open the [online Playground](https://spore-lang.dev/playground/).

```sh
curl -fsSL https://spore-lang.dev/install.sh | sh
spore --version
```

If your shell can't find `spore`, add `~/.local/bin` to your `PATH`. For a pinned release, manual downloads or uv, see the [installation guide](https://docs.spore-lang.dev/getting-started/). Pin the Python package: [PyPI 0.0.3](https://pypi.org/project/spore-lang/0.0.3/) is an older implementation despite its higher version number.

In an empty directory, download [the example above](https://spore-lang.dev/grow.sp) or save it as `grow.sp` yourself. If you saved it, skip the first command.

```sh
curl -fsSLO https://spore-lang.dev/grow.sp
spore check grow.sp
spore run grow.sp
```

Change only the body of `grow` to `n + 2` and run `spore check grow.sp` again. The compiler reports `type_mismatch` at the proof. Restore `n + 1` to make it pass.

## Language at a glance

| Question | How Spore expresses it |
| --- | --- |
| Which inputs are valid? | `Int when (self >= 0)` requires evidence that the integer is nonnegative. |
| What can a function do? | `->` marks pure, total computation. `~>` allows mutation, host calls and general recursion. [Callbacks can carry their own purity.](examples/tick.sp) |
| What must stay true? | Express equality with `~=` or describe [cubical paths](examples/paths.sp) with `~~`. The compiler checks [erased evidence](examples/README.md#check-the-laws-of-a-family) before dropping it at runtime. |
| How do I reduce precision without shrinking a bounding box? | [Round the endpoints outward](examples/float_bounds.sp) from `numeric.F64` to `numeric.F32` and check that they enclose the original coordinate. |
| What if the implementation is missing? | Write `@{}`. Inspect the goal with `spore check --json grow.sp` and [check a proposed fill](docs/hole-report.md) without editing the file. |
| Who cleans up a cancelled task? | `task` and `await` describe work. A driver runs it and coordinates [cancellation and cleanup](examples/README.md#cancel-an-acquisition). |

For a larger proof, the [streaming UTF-8 decoder](examples/formats/text/src/utf8.sp) shows that reading any two byte sequences separately leaves the decoder in the same state as reading their concatenation. This rules out bugs caused by chunk boundaries. It doesn't prove the decoder accepts exactly the valid inputs.

Using an agent? Give it the [Spore skill](skills/spore/SKILL.md) and ask it to fill only the hole, keeping signatures and proofs unchanged. Review the diff: [weakening the property](docs/verification.md#what-if-the-specification-is-wrong) can also make a check pass. To compare another implementation against a Spore specification, see [spore-verify](skills/spore-verify/SKILL.md).

[Learn Spore with a working program](https://docs.spore-lang.dev/language/) · [Editor setup and troubleshooting](https://docs.spore-lang.dev/tooling/) · [Standard library reference](https://docs.spore-lang.dev/reference/stdlib/)

## Build an application

Create a Unix command-line project in a fresh directory. The template pins a compatible [basic-cli](https://github.com/spore-lang/basic-cli) platform. The first fetch needs Git and a network connection.

```sh
spore new hello-app
cd hello-app
spore fetch
spore check
spore test
spore run
spore build
```

`spore run` prints `Hello, Spore!`. `spore build` produces `target/hello-app`. Once dependencies are fetched, checking, testing, running and building use local sources.

| Next task | Command |
| --- | --- |
| Inspect the bundled [standard library](stdlib/) | `spore doc List.fold_left_append` |
| Preview dependency changes | `spore sync --dry-run --json` |
| Restore the committed lock in CI | `spore sync --locked` |
| Compare with the interpreter | `spore run --interpret` |

**Building this checkout?** Pair Spore `0.0.1-alpha.6` with `basic-cli` `0.0.1-alpha.4`. [Update the platform and migrate the source together](examples/platform/README.md#package-sources). `Str.scalars` now returns `List[Scalar]`, `Byte` is an alias for `numeric.U8`, and buffer allocation and reads return `Option`. Use `Scalar.to_int` for a code point and `numeric.U8.to_int` to widen a byte.

### Run a tool without adding a dependency

`spore install NAME` prepares a registry tool. `spx NAME` runs it offline. Use `spx ./path` for a local project. Check the source before using `spx --fetch NAME`: it downloads **and runs** the tool. With alpha.6, run [SemVer from the checkout](examples/platform/README.md#registry-tools) using `spore fetch --locked examples/semver` and `spx ./examples/semver compare 1.0.0 2.0.0`. The indexed `semver@0.0.1-alpha.2` still needs Spore alpha.5.

### Configuring local caches

On Unix, check and native caches are private to your account. Inspect usage with `spore cache stats`. See the [application guide](https://docs.spore-lang.dev/applications/) for scripts, packages and cache settings.

### Sharing native builds across checkouts

Spore verifies the sources, locked dependencies, host interface and grants before reusing an executable. It doesn't cache the result of a previous run.

### Reusing successful checks

Only warning-free checks enter the cache. Force a fresh check with `SPORE_CACHE=off spore check`.

## Build a platform

An application selects a platform in `spore.toml`. The platform defines the interface the app can use and how the host starts it. The launcher selects a provider to implement the operations and decides which permissions to grant. The app cannot grant itself access.

From the root of a [matching source checkout](https://github.com/spore-lang/spore/releases), compare the same [application](examples/write-cli/README.md) before and after selecting its stdout provider:

```sh
spore audit examples/write-cli/app
spore audit examples/write-cli/app --host examples/write-cli/host.toml --json
spore run examples/write-cli/app --host examples/write-cli/host.toml
```

The app calls `cli.write`. The first audit shows that the platform’s `native.write` has no provider yet. With `--host`, the second traces the binding to the host operation `stdout.write_some` and lists `stdout.write` as a required capability. Both audits inspect dependencies without running the app. Only the last command prints `Hi, 孢子!`.

[Platform guide](https://docs.spore-lang.dev/platforms/) · [Implement a driver](examples/platform/README.md#implement-a-driver) · [Build a native application](examples/applications.md#build-machine-code)

## How Spore compares

These are starting points for choosing a language, not performance rankings. See [side-by-side comparisons with runnable examples](https://spore-lang.dev/compare/) (including Koka and MoonBit) on the website.

| Language | A familiar way to express a requirement | What to try in Spore |
| --- | --- | --- |
| [Lean 4](https://lean-lang.org/theorem_proving_in_lean4/Tactics/) | Prove a theorem about a definition with terms or tactics. | Write the theorem as a function returning evidence, as in `grows_by_one`. |
| [Idris 2](https://idris2.readthedocs.io/en/latest/tutorial/interactive.html) | Develop a program interactively from types and holes. | Inspect a hole’s context and check a candidate without changing the source. |
| [Agda](https://agda.readthedocs.io/en/latest/language/cubical.html) | Explore equality and paths in Cubical Agda. | Compare `~=` and `~~` in the [path examples](examples/paths.sp). |
| [F*](https://fstar-lang.org/tutorial/book/intro.html) and [Dafny](https://dafny.org/dafny/VerificationOptimization/VerificationOptimization) | Use automated solvers to discharge verification conditions. | Supply an explicit proof for a law and see which steps reduce by computation. |
| [Rust](https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html) | Use ownership to constrain resource use. | Follow a [handle across a close and slot reuse](examples/platform/README.md#combine-a-buffer-service-and-a-clock). |
| [Roc](https://www.roc-lang.org/docs/stable/langref/platforms/) | Separate applications from the platform that supplies effects. | Inspect an external declaration and its selected provider with `spore audit`. |

## Work on the compiler

Use the Rust toolchain in [rust-toolchain.toml](rust-toolchain.toml). Build and check an example without replacing an installed release:

```sh
git clone https://github.com/spore-lang/spore.git
cd spore
cargo run --locked -p spore -- check examples/grow.sp
```

For the full development environment, run `mise install`, `mise run setup`, `mise run check` and `mise run test`. Registry tests use Git in local temporary repositories. No signing key or registry account is needed.

[Follow a program through the compiler](docs/README.md) to find the right crate and tests for a change. The [driver](crates/sporec-driver) connects the [CLI](crates/spore) and [language server](crates/spore-lsp) to the compiler. The [native backend](crates/sporec-codegen) and [interpreter](crates/sporec-interp) share [execution contracts](crates/sporec-exec). The [experimental Core interpreter](bootstrap/README.md) is written in Spore.

## Formal verification

| What is checked? | How? |
| --- | --- |
| A program's claims | `spore check` checks the proofs in the program against their declared types. |
| The implementation's observable behavior | The [conformance suite](tools/conformance/README.md) compares compiler results with [specified cases](https://github.com/spore-lang/spore-spec/tree/main/spec/conformance). |
| Properties of the core calculus and runtime models | Language designers use [Agda](https://github.com/spore-lang/spore-spec/tree/main/proofs) to check proofs about those models. |

There is **no end-to-end proof of the Rust compiler or runtime**. See [verification results and assumptions](docs/verification.md) for the exact scope.

## Community and license

Join [GitHub Discussions](https://github.com/spore-lang/spore/discussions) for questions, type-system and proof discussions, or to share projects. [Report a bug](https://github.com/spore-lang/spore/issues) with the command, version, expected result and a minimal example. Report security issues [privately](SECURITY.md).

[Contributor guide](docs/README.md) · [Design history](EVOLUTION.md) · [Releases](docs/release.md) · [MIT license](LICENSE)
