---
name: spore
description: Write, check, format, debug, and structure Spore programs (`*.sp`, `spore.toml`), including filling explicit holes (`@{}`) under a fixed specification, dependent types, purity arrows (`->`, `~>`, `-[p]->`), refinements (`when`), identity and cubical path proofs (`~=`, `~~`), structured tasks (`task { ... }` / `await`), and Platform-hosted applications. Use when authoring or fixing Spore code; do not use for editing the Rust compiler crates inside the `spore` repository itself.
---

# Writing Spore Programs

Spore is a dependently typed language with strict purity separation (`->` pure/total vs. `~>` runtime effects), checked refinements (`when`), erased proofs (`erased`, `~=`, `~~`), pure structured task trees (`task.Task`), and explicit Platform boundaries (`spore.toml`).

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
spore fetch path/to/spore.toml  # once for a new Git pin, after reviewing its URL
spore check path/to/spore.toml
spore test path/to/spore.toml
spore run path/to/spore.toml -- arg1 arg2
spore build path/to/spore.toml -o target/app  # checked core + host runtime
./target/app arg1 arg2
```

For a native binary instead of a bundle, use `spore build --native SDK`
with an explicitly trusted `sporec` and Rust runtime directory. Unix
basic-cli projects also need the `spore-batch` release library beside
`spore`. Use fresh output paths and the same explicit grants in either
mode. See [native setup](../../examples/applications.md#build-machine-code).

For standalone scripts that take `os.FileRead`, opt in explicitly:

```bash
spore run --allow-file-read path/to/file.sp
```

If the separate `sporec` compiler is installed, `sporec build file.sp -o app`
links a pure scalar entry with `cc`. Use a new output path. This experimental
backend checks signed 64-bit arithmetic and does not support general records,
closures, tasks or Platform projects. Use `spore run` as the reference for
mathematical integers; a native build never falls back to it. With a matching
release `spore-rt` SDK and `rustc`, `sporec build --managed file.sp -o app`
compiles nullary programs with records, recursive calls, closures, unbounded
integers, natural numbers, induction, paths, `Ref` and `task.run`. Runtime
arrows do not grant host operations. `--object` is only for the scalar
backend. For a Unix basic-cli
project use a compatible project CLI with `spore build --native SDK`. It
resolves and checks the package graph before calling `sporec link`; do not
pass a project manifest as a standalone script or infer host grants.

To share native builds locally, set `SPORE_NATIVE_CACHE` to an absolute,
trusted directory outside the checkouts. Use `SPORE_NATIVE_CACHE_REPORT=1`
for hit and miss diagnostics, `sporec cache stats` for usage, and
`SPORE_NATIVE_CACHE_MODE=off` for an uncached comparison. Always choose a
fresh output path. Cache hits do not bypass type or proof checks.

## Fill a hole under a fixed specification

An explicit `@{}` marks unfinished work. Unlike `_`, it does not ask the checker to infer a solution.

1. Locate the requested hole, its expected type, the bindings in scope and any laws that mention the definition. Check the original file or project first so you can distinguish existing diagnostics from new ones.
2. Replace only the requested hole. Keep the signatures, purity, preconditions, law statements and tests fixed. Do not introduce an axiom to discharge a goal. If the goal seems false, report the conflicting obligation or a counterexample instead.
3. Inspect the diff and recheck the enclosing file or project. Report any remaining holes or failed checks. A passing example only covers the inputs it ran.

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
version = "0.1.0"
type = "application"

[project]
platform = "console"
entry = "src/main.sp"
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
   - `builtin` is preloaded automatically (`Int`, `Nat`, `Bool`, `Str`, `Unit`, `Empty`, `List`, `Either`, `W`, `Id`, `Path`, `Ref`, `HostHandle`, `HandleResult`, `true`, `false`, `refl`, `symm`, `trans`, `cong`, `funext`).
3. **Total elimination and no runtime failures.**
   - Integer `/` and `%` require `Int.NonZero` (`Int when Int.is_nonzero(self)`). Guard with `if Int.is_nonzero(y) { x / y } else { ... }` or pass `erased ok: when (Int.is_nonzero(y))`.
   - `let P = e;` requires an exhaustive pattern; use `if P = e { ... } else { ... }` or `match e { ... }` for fallible patterns.
   - Pattern bindings always introduce new variables with `let`: `Option.Some { value: let x } => x`.
4. **Short-circuit tuple matching vs. strict tuple values.**
   - `if (a(), b()) { ... } else { ... }` evaluates `b()` only if `a()` succeeds.
   - `let p = (a(), b()); if p { ... } else { ... }` evaluates both components strictly when constructing `p`.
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
| Non-structural recursion inside `->` | Provide an explicit `decreases expr` measure, use `Nat.inductor` / `List.inductor` / `Int.inductor`, or move to `~>`. |
| `if a == b` expecting `x ~= y` evidence | `==` returns `Bool`; use `if 0 = x` for pattern evidence or `Id` / `Path` proofs for `~=` / `~~`. |
| Expecting `x + 0 ~= x` by `refl(x)` | Open integer addition only reduces on known signs; prove by `Int.inductor` + `Nat.inductor`. |
| Using legacy v0 `uses [Effect]`, `perform`, `I64`, `?hole` | Current Spore uses `->`/`~>`/`-[p]->`, `Int`, `@{}` explicit holes, and Platform records / `task.Task`. |

## What to Copy

Verified, runnable templates in this repository (`examples/`):

| Need | Start from |
| --- | --- |
| Purity polymorphism & mutable `Ref` | [../../examples/tick.sp](../../examples/tick.sp) |
| Short-circuit tuple `if` / `match` | [../../examples/products.sp](../../examples/products.sp) |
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

- [references/errors.md](references/errors.md) — compiler diagnostic codes, root causes, and exact fixes.
- [references/stdlib.md](references/stdlib.md) — `builtin`, `os`, and `task` APIs, inductors, and path bridges.
- [references/architecture.md](references/architecture.md) — layering pure core, refinements, tasks, state machines, and Platform hosts.
