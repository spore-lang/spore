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

Two self-contained, user-facing skills live under `skills/` (copy or install either directory into your agent's skills folder; repository maintainer skills live separately under `.agents/skills/`):

- [`skills/spore`](skills/spore/SKILL.md) — authoring, debugging, and proving Spore programs (`*.sp`, `spore.toml`, `# /// script`, proofs, and `@{}` hole filling).
- [`skills/spore-verify`](skills/spore-verify/SKILL.md) — using Spore as a standalone formal specification and L1/L2 batch differential verification oracle for non-Spore codebases.

To [check a proposed fill without writing files](docs/hole-report.md), take the hole ID from `spore check --json examples/grow.sp` and run `spore check-fill examples/grow.sp --hole ID --expr 'n + 1'`.

Review the diff. The compiler checks the property you wrote. It cannot tell if someone [weakened the property](docs/verification.md#what-if-the-specification-is-wrong) to make a change pass.

## More experiments

- **Cancel an operation that just finished.** In [a race against a timeout](examples/README.md#cancel-an-acquisition), the timeout wins twice. One run needs no cleanup; in the other the host has already opened a resource. Run `cargo run --locked -p spore -- run examples/cancellation.sp` to see both traces.
- **Erase a proof without losing the check.** [Change one branch of `Option`'s `chain`](examples/README.md#check-the-laws-of-a-family) to discard a value. The result type still fits, but the left identity law fails. Spore checks `erased` proof fields before dropping them at runtime.
- **Try to reuse a closed handle.** A [buffer and clock service](examples/platform/README.md#combine-a-buffer-service-and-a-clock) reuses a slot. The host rejects the old handle even though its slot number is valid again.

On Unix, run `cargo run --locked -p spore-batch --example report` to combine a subprocess with two CPU jobs. The [batch host](examples/batch/README.md) grants one tool per instance. The program uses a [finite stream consumer](examples/streams/src/stream.sp) and returns `30`.

[Run four applications](examples/applications.md): compare SemVer releases, locate invalid UTF-8, run checks in parallel with Sprout, or inspect a proof that compiling an expression to stack instructions preserves its value.

## How Spore works

- **Declare and match branches as a group.** Write `type Flag { cases { Off; On; } }` and `match x { Flag.Off {} => false, Flag.On {} => true }`. Only `cases {}` declares zero branches; `type T {}` is an empty record. `cases` is contextual and `case` is an ordinary name.
- **Types can depend on values.** A refinement like `Int.NonZero` uses `when` to require evidence before division. Express equality with `~=`, or use [cubical paths](examples/paths.sp) (`~~`) to describe how two endpoints are connected.
- **Choose what proofs can unfold.** Within its module, `grow` unfolds in proofs. With `pub fn grow`, callers can use an exported law such as `grows_by_one`. With `pub open fn grow`, they can also unfold the definition. Each helper needs its own `open`; its name stays private without `pub`.
- **Purity is visible in signatures.** `->` marks pure, total functions that can compute inside types. `~>` permits mutation, host calls and general recursion. A [higher-order function](examples/tick.sp) can inherit a callback's purity with `-[p]->`.
- **Take immutable snapshots of mutable bytes.** A [binary header](examples/byte_buffer.sp) can be updated in place through a `ByteBuffer` alias. A snapshot exposes ordinary `List[Byte]` data that stays unchanged across later writes.
- **Tasks describe work before it runs.** `task { ... }` and `await` build a pure task tree. At runtime, `task.run` coordinates requests, cancellation and cleanup with a [driver](examples/platform/README.md#implement-a-driver). A [Platform](examples/platform/README.md) supplies the application's I/O operations.

## Install and explore

Install the [native release](docs/release.md#consuming-published-releases) or run `uv tool install 'spore-lang==0.0.1a6'`. Use `0.0.1-alpha.5` or later for `sync`, `remove` and `uninstall`. To build from source instead, run these commands from the repository root:

```sh
cargo install --path crates/spore --locked
spore check --verbose examples/algebra.sp
spore run examples/platform/spore.toml -- hello
spore doc List.fold_left_append
spore doc -f html -o stdlib.html
```

One install provides six commands. `sp` is `spore`, `spx` and `sporex` are `spore x`, and `spc` is [the compiler `sporec`](examples/applications.md#export-a-scalar-function-to-c). The shortcuts launch their installed companions, not shell aliases or programs found on `PATH`. Keep them together. To install **only** `spore`, add `--bin spore` to the install command. `spore x` works either way.

The [WebAssembly target](examples/applications.md#export-a-scalar-function-to-webassembly) exports pure scalar functions from `sporec build --wasm`.
Use [`--wasm-batch`](examples/applications.md#process-columns-of-inputs-in-webassembly) to supply columns of inputs and read a status and result for each row.

```sh
sp c examples/grow.sp         # check
sp r examples/grow.sp         # run → 42
sp t examples/exprc.sp        # test
sp b examples/exprc.sp        # build
spx ./examples/platform --help  # prints the literal argument --help
spc run examples/grow.sp      # reference evaluator
```

The [standard library](stdlib/) preloads `builtin`, including exact rationals (`Rat`), Unicode scalar values (`Scalar`) and `Option`. Use `import numeric;` for fixed-width integers and floating-point operations, `import os;` for byte paths and directories, and `import task;` for tasks and cleanup. [Directory access](examples/README.md#read-directory-metadata) requires an explicit `--allow-file-read` grant on Unix. `basic-cli` is a separate platform package.

**The bundled modules are experimental.** Public names and signatures may change without a deprecation period. Pin the compiler revision with its bundled library. `spore doc -f json` lists the public API offline, including any deprecation notes. Add `-l zh-Hans` for Simplified Chinese. The new toolchain starts at `0.0.1-alpha.1` (`0.0.1a1` in Python packages). [PyPI 0.0.3](https://pypi.org/project/spore-lang/0.0.3/) is an older implementation despite the higher version number.

Use `spore audit PATH` to inspect assumptions, external declarations and their dependencies without executing a program. See the [Spore stdout provider](examples/write-cli/README.md) for a complete `extern fn` and `--host` example.

`spore check`, `spore test` and `spore run` accept a project directory or default to the current project. Checking and testing do not require a host. `spore test` runs pure `fn test_*() -> Bool` functions in the application or selected file without invoking `main`. It fails if no tests are found, a signature is invalid or a test returns `false`.

For large suites, `spore test --native [PATH]` compiles the same tests into one native executable. Each test gets a fresh runtime without platform bindings. Compilation counts toward total time and the usual native program size limit applies. Omit `--native` to use the interpreter.

### Run a script

`spore run --script examples/grow.sp` runs a standalone `.sp` file natively (using the [native cache](#configuring-local-caches) by default on Unix). Pass `--interpret` to select the reference interpreter explicitly. Plain files need no metadata. For arguments and I/O, put a commented TOML block before the first declaration or import, as in [argc.sp](examples/scripts/argc.sp):

```spore
#!/usr/bin/env -S spore run --script
# /// script
# requires-spore = ">=0.0.1-alpha.1"
# platform = "basic-cli"
#
# [dependencies]
# basic-cli = "=0.0.1-alpha.4"
# ///
```

On Unix, use this checkout's CLI on `PATH`. The released compiler `0.0.1-alpha.2` still expects the old syntax, even though its version satisfies the script header:

```sh
spore fetch --locked --script examples/scripts/argc.sp
spore check examples/scripts/argc.sp
spore test examples/scripts/argc.sp
spore run --script examples/scripts/argc.sp status --json  # 2
./examples/scripts/argc.sp --help                         # 1
spx examples/scripts/argc.sp --help                       # 1
spore build examples/scripts/argc.sp -o target/argc
```

Files with a leading `# /// script` block are recognized automatically by `check`, `test`, `run`, `build`, `fetch`, `sync`, `update`, `why` and `spx`; pass `--script` explicitly in shebangs, to forward every argument after `FILE.sp` (including `--`, `--fetch`, `--interpret` and `--allow-*`), or to isolate a plain `.sp` file.

`requires-spore` checks the installed version in both `spore.toml` (`[package]`) and `# /// script`; it never installs another compiler. Inline script headers also support optional `entry` (default `main`) and `platform-packages`, matching `spore.toml` ([manifest schema](schemas/spore-manifest.schema.json), [script schema](schemas/spore-script.schema.json), [lockfile schema](schemas/spore-lock.schema.json)). A platform must be a direct dependency. Local paths and imported sibling modules resolve beside the script, independently of any surrounding project. After adding or changing a registry dependency in the header, run `spore sync --script FILE.sp` and commit `FILE.sp.lock` alongside the script. Checking, testing, running and building stay offline.

Put host grants **before** the script path. Metadata cannot grant permissions. Only execute a trusted shebang directly: the OS lets it choose the command and options.

### Create a Unix project

Use Spore `0.0.1-alpha.6` with `basic-cli` `0.0.1-alpha.4`. Upgrade both together.
`Str.scalars` now returns `List[Scalar]`. Use `Scalar.to_int` for a code point.
`Byte` is an alias for `numeric.U8`. Write `255u8` for a byte and use
`numeric.U8.to_int` to widen it. Buffer allocation and reads return `Option`.

The template requests [basic-cli](https://github.com/spore-lang/basic-cli) `=0.0.1-alpha.4` and includes `spore.lock`. The first `fetch` needs Git and network access to restore the pinned sources, but does not query the [Spore registry](https://github.com/spore-lang/spore-registry). After that, `check`, `test`, `run` and `build` verify [local sources](examples/platform/README.md#package-sources) without invoking Git or downloading packages.

```sh
spore new hello-app
spore fetch hello-app
spore check hello-app
spore test hello-app
spore run hello-app
spore build hello-app
./target/hello-app
```

Run `spore search` to browse the registry, or `spore search cli --json` to inspect matching source pins without fetching package code. For [multi-target packages](examples/platform/README.md#one-package-with-a-library-and-tool), search distinguishes `library`, `platform` and `tool`. Legacy dependency records still appear as `package`.

Use `spore add NAME[@REQUIREMENT]` to add a registry dependency and `spore remove NAME` to remove a direct dependency. Packages still required by other dependencies stay in the lock.

After editing `spore.toml` by hand, run `spore sync` to restore sources and bring `spore.lock` up to date, preferring versions already locked. Commit both files. In CI, `spore sync --locked` (like `spore fetch --locked`) restores the reviewed graph without changing the lock or consulting the index. Use `spore update` to look for newer compatible versions. [Local paths and pinned Git sources](examples/platform/README.md#package-sources) are also supported.

Use `spore sync --dry-run --json` to preview lock changes without writing the project or downloading package sources. A change to a requirement alone can give `lock_changed: true` with an empty `changes` list.

Run `sp why basic-cli hello-app` to see which requirements select the platform. The template pins an exact version, so `spore update` will not change it automatically. To upgrade an older project, [migrate the source and change the requirement](examples/platform/README.md#package-sources) in `spore.toml`. Keep the old lock, run `spore update --dry-run hello-app` to preview, then `spore update hello-app` to apply. The preview reads the index without downloading sources or editing the project.

With [signed publication](examples/platform/README.md#signed-publication) enabled, preview a registered package or tool with `spore publish --dry-run`. `spore publish` pushes a signed tag, submits a separately signed request and waits for the release to appear in the Git index. If the reply is lost, check `spore publish --status`.

### Run a tool without adding a dependency

With Spore `0.0.1-alpha.6`, run the [SemVer](examples/platform/README.md#registry-tools) example in this checkout using `spore fetch --locked examples/semver` and `spx ./examples/semver compare 1.0.0 2.0.0`.

The registry version `semver@0.0.1-alpha.2` pins `basic-cli` `0.0.1-alpha.3`. Use Spore `0.0.1-alpha.5` for the following registry example.

```sh
spore search semver --json
spore install semver                      # build without running
spx semver compare 1.0.0 2.0.0            # less, offline
spx semver validate 1.0.0                 # valid
```

Repeat `spore install semver` to upgrade the offline default. It prefers the latest active stable release, falling back to prereleases. An exact install (`semver@0.0.1-alpha.2`) leaves the default alone. Neither form edits your project or `PATH`.

`spore uninstall semver` removes all prepared versions of the tool. To remove just one, use `spore uninstall semver@0.0.1-alpha.2`. Removing the default leaves no default; run `spore install semver` to set one again. Uninstall works offline and keeps shared caches.

`spx name` never downloads or searches for a local program. `spx --fetch name` fetches **and runs** a registry tool. Check the name and source first. Put grants **before** the target. `spx semver --help` passes `--help` to SemVer; `spx --help` describes the runner. The selected version and commit go to stderr; stdout and the exit status belong to the application.

### Build for the current machine

```sh
spore build examples/exprc.sp -o target/exprc
target/exprc
spore build examples/platform -o target/echo
target/echo hello
```

`spore build` checks the entry point, proofs and host interface, then compiles to machine code without running the application. The installed `spore` includes the compiler and runtime. You don't need Rust or a separate linker to build applications. Without `-o`, the output is `target/<name>`. A rebuild can replace a recognized Spore executable, not an unrelated file.

By default, `spore run` compiles and runs native code. If the native cache is disabled or unavailable, it uses a temporary executable. Use `spore run --interpret examples/exprc.sp` to compare the reference interpreter explicitly. A failed native build never switches modes. See [how native builds work](examples/applications.md#build-machine-code) for size limits and the separate scalar C interface.

Built plain files have no host capabilities. Platform scripts and projects apply the [selected permissions](examples/platform/README.md#run-a-unix-basic-cli-application) to each launch's arguments. Never grant execution for untrusted arguments. On macOS, Spore uses `/usr/bin/codesign` for ad hoc signing and verification, not release signing or notarization.

### Configuring local caches

On Unix, Spore caches warning-free checks (`check`) and native builds (`native`) in `~/.cache/spore` by default. No configuration file is required. To cache only checks, add this to `~/.config/spore/config.toml`.

```toml
[cache]
enabled = ["check"]
```

List the caches you want in `enabled`. Use `["native"]` for native builds only, `["check", "native"]` for exactly these two, or `[]` to disable caching. Omit `enabled` to use all available caches. To move the cache, set `dir` to a trusted absolute path outside the checkout.

For one command, `SPORE_CACHE` replaces the entire list with comma-separated names. Use `all` or `off` alone to enable or disable every cache. `SPORE_CACHE_DIR` overrides only the directory. The CLI ignores older per-cache environment variables.

```sh
SPORE_CACHE=check,native spore cache stats
SPORE_CACHE=off spore check examples/exprc.sp
SPORE_CACHE=check SPORE_CACHE_DIR="$HOME/.cache/spore-ci" spore check examples/exprc.sp
```

`spore` and `sporec` read the user file once per process. Neither project files nor `SPORE_HOME` (package storage) supply cache settings. In `[cache]`, set `report = true` to trace hits and misses on stderr, `read-only = true` to prevent writes and age updates, or `salt = "ci"` to isolate keys. These options apply to both caches. Use `spore cache stats` to see the effective list, directory and usage as JSON.

Keep both cache subdirectories private to your account. The compiler checks ownership and permissions. Checksums can detect accidental damage, but anyone who can write to the cache must be trusted. If the cache is unavailable, compilation proceeds normally.

### Sharing native builds across checkouts

For native `run`, `build` and `x`, Spore verifies the source graph, locked dependencies and provider permissions on each invocation. Reusing a verified executable requires a warning-free build with the same toolchain, module names and contents, manifests, pins, provider interface and grant rules. Even an edit to an erased proof invalidates that hit.

`run` launches the verified file directly. `build` publishes an independent copy. Runtime permissions and results are never cached. `test` and `run --interpret` always check the sources.

The `spore-native-v1/` budget defaults to 512 MiB. Set `native-bytes` in `[cache]` to change it. Writes and `spore cache gc` trim older entries first, skipping executables in use. This can temporarily leave the store over budget. Use `spore cache gc --dry-run` to preview removals. Top-level usage counters refer to native builds.

### Reusing successful checks

`spore check`, `spore watch` and `sporec check` resolve the current inputs before looking up a warning-free success. The key includes the toolchain, ordered module names, exact sources, entry, manifests and locked dependencies. Hits use the current output format. Errors and warnings are always regenerated. Use `--verbose` or `SPORE_CACHE=off` to force a full check.

With the check cache enabled, `spore watch` can also reuse higher-order termination analysis across edits. The language server keeps one such snapshot in memory until the last document closes. Both still check the current declarations and regenerate diagnostics.

`spore-check-v1/` stores up to 128 fingerprints per first byte, replacing the oldest on insertion. Its payload is capped at 1 MiB independently of native GC. See `check` in `spore cache stats` for its usage.

## Verification and open questions

You don’t need Agda to write, check, or run Spore programs. `spore check` verifies proofs directly in your `.sp` files.

Language designers use [Agda](https://github.com/spore-lang/spore-spec/tree/main/proofs) to model Spore’s core calculus and runtime semantics and prove properties of those models. The [conformance suite](https://github.com/spore-lang/spore-spec/tree/main/spec/conformance) compares [compiler observations](tools/conformance/README.md) with the specification. There is no end-to-end proof of the Rust compiler or runtime.

Two questions we are exploring:

- What context should a hole expose so that a person or an agent can fill it without changing the specification?
- How can we show that the executor follows the cancellation model for arbitrary nested races, including replies that arrive during cleanup?

See [verification results and assumptions](docs/verification.md). If a check surprises you, [share a small reproducer](https://github.com/spore-lang/spore/issues) with the command, revision and expected result. Report security issues [privately](SECURITY.md).

## Development

The [compiler](crates/sporec-driver) connects the [native backend](crates/sporec-codegen) and [Rust interpreter](crates/sporec-interp) to the same [execution contracts](crates/sporec-exec). This repository also contains the [CLI](crates/spore), [language server](crates/spore-lsp) and [standard library](stdlib/). The [language specification](https://github.com/spore-lang/spore-spec) lives separately. The [bootstrap directory](bootstrap/README.md) contains the experimental Core interpreter written in Spore. The original bootstrap compiler is archived at `archive/bootstrap-v0`.

The registry integration tests use Git and GnuPG (`gpg` and `gpgconf`) with a temporary signing key. No personal key or registry account is needed.

```sh
mise install
mise run setup
mise run check
mise run test
```

[Contributor guide](AGENTS.md) · [Design history](EVOLUTION.md) · [MIT license](LICENSE)
