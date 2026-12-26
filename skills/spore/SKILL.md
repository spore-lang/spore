---
name: spore
description: Write, check, format, debug, structure, and prove Spore programs (`*.sp`, `spore.toml`, `# /// script`), including filling explicit holes (`@{}`) under a fixed specification, dependent types, purity arrows (`->`, `~>`, `-[p]->`), refinements (`when`), identity and cubical path proofs (`~=`, `~~`), induction and termination (`decreases`), structured tasks (`task { ... }` / `await`), and Platform-hosted applications. Use when authoring, debugging, or proving Spore code. Do not use for editing the Rust compiler crates inside the `spore` repository itself, and do not use as an external formal-specification or differential-testing oracle for non-Spore codebases (use the `spore-verify` skill instead).
---

# Writing Spore Programs

Spore is a dependently typed language with strict purity separation (`->` pure/total vs. `~>` runtime effects), checked refinements (`when`), erased proofs (`erased`, `~=`, `~~`), pure structured task trees (`task.Task`), and explicit Platform boundaries (`spore.toml`).

## Choose Your Focus

| Goal | Where to read |
| --- | --- |
| Engineering apps, CLIs, scripts, tasks, and Platform hosts | [references/architecture.md](references/architecture.md), plus [references/stdlib.md](references/stdlib.md) and [references/errors.md](references/errors.md) |
| Theorem proving and proof engineering (`~=`, `~~`, `funext`, inductors, `decreases`, stuck reductions, proof holes) | [references/proving.md](references/proving.md), plus [references/stdlib.md](references/stdlib.md) and [references/errors.md](references/errors.md) |
| Formal contracts and L1/L2 differential verification for a non-Spore codebase (Python, Rust, Go, TypeScript, C++) | Switch to the standalone `spore-verify` skill |

## Inner Loop

Verify every edit through the toolchain before moving on:

```bash
spore check path/to/file.sp          # parse + type/purity/termination/erasure check
spore check --json path/to/file.sp   # structured diagnostics with spans and codes
spore format --check path/to/file.sp # verify canonical formatting (or drop --check to format)
spore run path/to/file.sp            # execute standalone `main`
```

For Platform projects, pass a directory or `spore.toml`, or run inside the project.
`check` validates the project without linking a host. Put pure nullary Boolean
functions named `test_*` in the application's modules; `test` runs them without
calling the entry point or granting any host operations.

```bash
spore fetch path/to/spore.toml  # restore sources; resolve registry versions if unlocked
spore check path/to/spore.toml
spore test path/to/spore.toml
spore run path/to/spore.toml -- arg1 arg2
spore build path/to/spore.toml -o target/app  # standalone native executable
./target/app arg1 arg2
```

Review and commit the application's `spore.lock`. Use `spore fetch --locked`
to reproduce it, `spore add NAME[@REQUIREMENT]` for a new direct dependency,
and `spore update` only to re-resolve versions deliberately. Inspect a pin
with `spore why NAME --json` or preview changes with `spore update --dry-run --json`.
The preview reads the index but does not install sources. See [package sources](../../examples/platform/README.md#package-sources).

For [signed publication](../../examples/platform/README.md#signed-publication),
use `spore publish --dry-run` to preview committed sources. Only submit on
explicit request: `spore publish` pushes a signed tag and submits a separate
signed request. Only `published` confirms an active pin. On `accepted` or
`unknown`, check `spore publish --status` at the same commit; never move the tag.

`sp` is `spore`; `spc` is the compiler `sporec`. `spore x` (`spx` or `sporex`)
runs an explicit local path or a prepared [registry tool](../../examples/platform/README.md#registry-tools).
Never add `--fetch` implicitly: it authorizes fetching **and running** a tool
with its own lock. An unversioned fetch prefers a stable release but can run
an active prerelease if no stable one is available. Put grants before the target,
never in application arguments.

For [scripts with inline TOML](../../examples/scripts/argc.sp), `# /// script`
headers are auto-detected by `fetch`, `check`, `test`, `run`, `build`, `update`,
`why` and `spx`; pass `--script` explicitly in shebangs, to isolate a plain
`.sp` file, or to forward every argument after `FILE.sp` (including `--`). Keep
`FILE.sp.lock` next to `FILE.sp` for registry dependencies. Inline headers share
`requires-spore`, `platform`, `entry`, `platform-packages` and `[dependencies]`
with `spore.toml`.

`spore build` and `spore run` (including `--script`) compile to machine code
using the installed CLI and share `SPORE_NATIVE_CACHE` when configured. An exact
hit on a warning-free build skips elaboration. Use `spore check` to recheck
proofs unconditionally. For a differential check, run the same input with `spore run --interpret` (or
`spore run --interpret --script`) and the same explicit grants. Report native
build errors rather than switching modes to make a test pass. See
[native limits](../../examples/applications.md#build-machine-code).

For standalone scripts that take `os.FileRead`, opt in explicitly:

```bash
spore run --allow-file-read path/to/file.sp
```

## Fill a hole under a fixed specification

An explicit `@{}` marks unfinished work. Unlike `_`, it does not ask the checker to infer a solution.

1. Run `spore check --json PATH` on the original project or standalone file. Match `diagnostics[].primary_span` to the authorized `@{}`. Keep its [HoleReport v1](../../docs/hole-report.md) ID and review the goal, bindings, evidence and actual laws. Checking stops at the first error.
2. Use `spore check-fill PATH --hole ID --expr 'EXPRESSION'` with the original ID. This checks one expression in memory. Only the author may authorize `--apply` for that exact reviewed expression and snapshot. Never refresh a stale ID to accept a changed requirement. If the goal seems false, report the conflicting obligation or a counterexample.
3. Apply only the checked edit if authorized and the original is unchanged. Keep signatures, purity, preconditions, law statements, tests and dependencies fixed. Do not introduce an axiom. Inspect the diff, recheck the enclosing project and run its tests.

## Minimal Complete Examples

### Standalone script (`src/main.sp`)

```spore
fn safe_div(x: Int, y: Int, fallback: Int) -> Int {
    if Int.is_nonzero(y) { x / y } else { fallback }
}

fn twice[p: Purity](step: () -[p]-> Int) -[p]-> Int {
    step() + step()
}

fn main() ~> (: Int, : Int) {
    let cell = Ref.new(10);
    let total = twice(() => {
        let next = Ref.get(cell) + 1;
        Ref.set(cell, next);
        next
    });
    (safe_div(42, 2, 0), total)
}
```

### Multi-file Platform project (`spore.toml` + `src/main.sp`)

```toml
[package]
name = "hello-console"
version = "0.0.1-alpha.1"
type = "application"

[project]
platform = "console"
default-entry = "app"

[entries.app]
path = "main.sp"
binding = "main"

[dependencies]
console = { path = "console" }
```

## Core Language Mental Model

1. **Two arrows plus purity polymorphism.**
   - `A -> B` (`A -[Pure]-> B`): pure and total; eligible for compile-time definitional reduction. Cannot use `Ref`, host operations, or unproved recursion.
   - `A ~> B` (`A -[Runtime]-> B`): general runtime computation; allowed to mutate `Ref`, invoke platform operations, call `task.run`, or diverge.
   - `A -[p]-> B` with `[p: Purity]`: polymorphic over purity; callers automatically solve the minimal purity (`Pure` if pure callbacks, `Runtime` if any runtime call).
2. **Whole-module imports only.**
   - Write `import task;`, `import os;`, or `import helper;` and qualify members at use sites (`task.Task`, `os.Path`, `helper.fn_name`).
   - `builtin` is preloaded automatically (`Int`, `Nat`, `Bool`, `Str`, `Unit`, `Empty`, `List`, `Array`, `Either`, `WellFoundedTree`, `Id`, `Path`, `Ref`, `HostHandle`, `HandleResult`, `true`, `false`, `refl`, `Id.reverse`, `Id.compose`, `Id.map`, `funext`).
   - `[1, 2]` constructs a `List[Int]`. For repeated indexed reads use `let xs = Array.from_list[Int]([1, 2]);` and `xs.get_or(1, 0)`. Negative and out-of-range indices return the supplied fallback.
3. **Total elimination and no runtime failures.**
   - Declare branches directly: `type Flag { cases { Off; On; } }`. No `case`, `type` or `pub` prefix. Match with `match x { Flag.Off {} => false, Flag.On {} => true }`. Use `cases {}` for an empty family, not an empty record. `cases` is contextual; `case` is an ordinary name.
   - Integer `/` and `%` require `Int.NonZero` (`Int when Int.is_nonzero(self)`). Guard with `if Int.is_nonzero(y) { x / y } else { ... }` or pass `erased ok: when (Int.is_nonzero(y))`.
   - On the development compiler, direct proof inputs are tried in declaration order. Supply `valid` explicitly if the choice matters. `W_UNUSED_EVIDENCE` flags unconsumed proofs; `W_STRICT_CONDITION` points to a later effect that still runs if an earlier component fails. Use nested conditions for conditional effects.
   - On the development compiler, `match d { let x when Int.is_nonzero(x) => n / x, _ => 0 }` tries the next arm if the guard fails. Use `when`, not `if`. Only unguarded patterns count for coverage; only successful guards supply evidence.
   - `let P = e;` requires an exhaustive pattern; use `if P = e { ... } else { ... }` or `match e { ... }` for fallible patterns.
   - Pattern bindings always introduce new variables with `let`: `Option.Some { value: let x } => x`.
4. **Tuples are data, not control flow.**
   - On the development compiler, `if a(), b()` and `if (a(), b())` both evaluate the entire tuple once, left to right, just like `let p = (a(), b()); if p`.
   - For a conditional second call or a dependency on a pattern binding, use nested `if` or a `match` guard. This also works with older compilers that skipped later components.
5. **Proofs and erasure.**
   - Use `~=` for propositional identity (`Id`) and `~~` for cubical paths (`Path`, introduced with `@i => ...` and projected with `p@0` / `p@1` / `p@i`).
   - Mark proof-only parameters and record fields `erased` so they occupy zero runtime slots while still being fully checked.
6. **Pure tasks, runtime drivers.**
   - `task { let x = await t1; x + await t2 }` builds pure `task.Task` data (`->`).
   - `task.run(driver, entry)` executes the tree at the `~>` boundary with guaranteed uninterruptible `Cleanup` across cancellation, `Race`, and `All`.

## Habits to Drop

| Habit from other languages | What Spore requires instead |
| --- | --- |
| `import os.Path;` or `import task as t;` | Whole-module `import os;` / `import task;` and qualified `os.Path` / `task.Task`. |
| `Option.Some { value: x } => x` (bare binder) | Write `let` on every new pattern variable: `Option.Some { value: let x } => x`. |
| `None` or `Nat.Zero` without braces | Zero-field constructors always require `{}`: `Option[Int].None {}`, `Nat.Zero {}`. |
| `(Int, Int)` or `()` as a tuple **type** | Tuple types use colons: `(:)` for unit, `(: Int,)` for 1-tuple, `(: Int, : Str)` for pair. |
| `x / y` on a bare `y: Int` | Guard with `if Int.is_nonzero(y) { x / y } else { ... }` or pass `Int.NonZero`. |
| Calling `Ref.new` or `task.run` inside `->` | Change the signature arrow to `~>` (or `-[p]->` when delegating to a callback). |
| Non-structural recursion inside `->` | Provide an explicit `decreases expr` measure, use `Nat.induct` / `List.induct` / `Int.induct`, or move to `~>`. |
| `if a == b` expecting `x ~= y` evidence | `==` returns `Bool`; use `if 0 = x` for pattern evidence or `Id` / `Path` proofs for `~=` / `~~`. |
| Expecting `x + 0 ~= x` by `refl(x)` | Open integer addition only reduces on known signs; prove by `Int.induct` + `Nat.induct`. |
| Using legacy v0 `uses [Effect]`, `perform`, `I64`, `?hole` | Current Spore uses `->`/`~>`/`-[p]->`, `Int`, `@{}` explicit holes, and Platform records / `task.Task`. |

## What to Copy

Verified, runnable templates in this repository (`examples/`):

| Need | Start from |
| --- | --- |
| Purity polymorphism & mutable `Ref` | [../../examples/tick.sp](../../examples/tick.sp) |
| Strict tuple `if` / `match` | [../../examples/products.sp](../../examples/products.sp) |
| Pure `task { ... }` block | [../../examples/tasks.sp](../../examples/tasks.sp) |
| Bracketed `Task.with_resource` & custom `Driver` | [../../examples/driver.sp](../../examples/driver.sp) |
| Staged task plans (`Task.request_then`) | [../../examples/plan.sp](../../examples/plan.sp) |
| Structural recursion via method receiver | [../../examples/counter.sp](../../examples/counter.sp) |
| Subtype projection (`<:`) & erased `Id` proof | [../../examples/projection.sp](../../examples/projection.sp) |
| Cubical dimensions & `Path` | [../../examples/paths.sp](../../examples/paths.sp) |
| Dependent algebraic structures & erased laws | [../../examples/algebra.sp](../../examples/algebra.sp) |
| Higher-kinded families & `funext` | [../../examples/monad.sp](../../examples/monad.sp) |
| Read-only Unix directory access (`os.FileRead`) | [../../examples/directory.sp](../../examples/directory.sp) |
| Console Platform project (`spore.toml`) | [../../examples/platform/README.md](../../examples/platform/README.md) |
| Shared service protocol & `HostHandle` leases | [../../examples/services/src/main.sp](../../examples/services/src/main.sp) |

## References

Read on demand when debugging or designing larger modules:

- [references/proving.md](references/proving.md) — term-mode proof patterns, `Bool`/branch reduction workarounds, cubical path boundaries, and induction recipes.
- [references/errors.md](references/errors.md) — compiler diagnostic codes, root causes, and exact fixes.
- [references/stdlib.md](references/stdlib.md) — `builtin`, `os`, and `task` APIs, inductors, and path bridges.
- [references/architecture.md](references/architecture.md) — layering pure core, refinements, tasks, state machines, Platform hosts, and practical engineering boundaries.
