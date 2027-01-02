---
name: spore
description: Write, check, format, debug, structure, and prove Spore programs (`*.sp`, `spore.toml`, `# /// script`), including filling explicit holes (`@{}`) under a fixed specification, dependent types, purity arrows (`->`, `~>`, `-[p]->`), refinements (`when`), module visibility and unfolding (`pub`, `open`), identity and cubical path proofs (`~=`, `~~`), induction and termination (`decreases`), structured tasks (`task { ... }` / `await`), and Platform-hosted applications. Use when authoring, debugging, or proving Spore code. Do not use for editing the Rust compiler crates inside the `spore` repository itself, and do not use as an external formal-specification or differential-testing oracle for non-Spore codebases (use the `spore-verify` skill instead).
---

# Writing Spore Programs

Spore is a dependently typed language with strict purity separation (`->` pure/total vs. `~>` runtime effects), checked refinements (`when`), explicit cross-module unfolding (`open`), erased proofs (`erased`, `~=`, `~~`), pure structured task trees (`task.Task`), and explicit Platform boundaries (`spore.toml`).

## Choose Your Focus

| Goal | Where to read |
| --- | --- |
| CLI, `spore.toml`, lockfiles, `# /// script`, `spx`, publishing, local caches, `HoleReport v1` | [references/cli-and-packages.md](references/cli-and-packages.md) |
| Engineering apps, CLIs, tasks, state machines, and Platform hosts | [references/architecture.md](references/architecture.md), plus [references/stdlib.md](references/stdlib.md) and [references/errors.md](references/errors.md) |
| Theorem proving and proof engineering (`~=`, `~~`, `funext`, inductors, `decreases`, stuck reductions, proof holes) | [references/proving.md](references/proving.md), plus [references/stdlib.md](references/stdlib.md) and [references/errors.md](references/errors.md) |
| Formal contracts and L1/L2 differential verification for a non-Spore codebase (Python, Rust, Go, TypeScript, C++) | Switch to the standalone `spore-verify` skill |

## Inner Loop

Verify every edit through the toolchain before moving on:

```bash
spore check path/to/file.sp              # parse + type/purity/termination/erasure check
spore check --json path/to/file.sp       # structured diagnostics with spans and codes
spore format --check path/to/file.sp     # verify canonical formatting (drop --check to format)
spore test path/to/file.sp               # run pure nullary `fn test_*() -> Bool` checks
spore run path/to/file.sp                # compile natively and execute standalone `main`
spore run --interpret path/to/file.sp    # compare against the reference interpreter
spore build path/to/file.sp -o target/app
```

For Platform projects, pass a project directory or `spore.toml`, or run inside the project (`spore fetch`, `check`, `test`, `run`, `build`). For standalone Unix scripts taking `os.FileRead`, opt in explicitly with `spore run --allow-file-read path/to/file.sp`. See [references/cli-and-packages.md](references/cli-and-packages.md) for lockfiles, `# /// script`, `spx`, `spore publish`, and local caches.

## Fill a hole under a fixed specification

An explicit `@{}` marks unfinished work. Unlike `_`, it does not ask the checker to infer a solution.

1. Run `spore check --json PATH` on the original project or standalone file. Match `diagnostics[].primary_span` to the authorized `@{}`. Keep its [HoleReport v1](references/cli-and-packages.md#holereport-v1) ID and review the goal, bindings, evidence, and related signatures. Checking stops at the first error.
2. Run `spore check-fill PATH --hole ID --expr 'EXPRESSION'` with the original ID. This checks one expression in memory without modifying files. Only the author may authorize `--apply` for that exact reviewed expression and snapshot. Never refresh a stale ID to accept a changed requirement. If the goal seems false, report the conflicting obligation or a counterexample.
3. Apply only the checked edit if authorized and the original is unchanged. Keep signatures, purity, preconditions, law statements, tests, and dependencies fixed. Do not introduce an axiom. Inspect the diff, recheck the enclosing project, and run its tests.

## Minimal Standalone Example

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

## Core Language Mental Model

1. **Two arrows plus purity polymorphism.**
   - `A -> B` (`A -[Pure]-> B`): pure and total; eligible for compile-time definitional reduction. Cannot use `Ref`, host operations, or unproved recursion.
   - `A ~> B` (`A -[Runtime]-> B`): general runtime computation; allowed to mutate `Ref`, invoke platform operations, call `task.run`, or diverge.
   - `A -[p]-> B` with `[p: Purity]`: polymorphic over purity; callers solve the minimal purity automatically.
2. **Whole-module imports, `pub` vs. `open`, and member namespaces.**
   - Write `import task;`, `import os;`, or `import helper;` and qualify members at use sites (`task.Task`, `os.Path`, `helper.fn_name`). `builtin` is preloaded automatically.
   - Ordinary definitions unfold within their declaring module. Across modules, `pub` exports a name while `open` permits a `fn` or `static` body to unfold in proofs; every helper along an unfolding chain needs its own `open`. Without `open`, rely on exported laws.
   - Type-owned declarations (types, constructors, functions, statics) and instance-owned members (fields, methods) occupy distinct namespaces; qualify type-owned members on the type and access instance members on values.
   - `[1, 2]` constructs a `List[Int]`. For repeated indexed reads, use `let xs = Array.from_list[Int]([1, 2]);` and `xs.get_or(1, 0)`.
3. **Total elimination, `cases`, guards, `cyclic type`/`rec`, and no runtime failures.**
   - Declare branches directly: `type Flag { cases { Off; On; } }` (no `case`, `type`, or `pub` prefix). Match with `match x { Flag.Off {} => false, Flag.On {} => true }`. Use `cases {}` for an empty family (`type T {}` is an empty record). `cases` is contextual; `case` is an ordinary name.
   - Ordinary `type` values are strictly acyclic and reclaimed immediately by plain RC (including `Ref[A]`, which requires an acyclic carrier). To build finite recursive graphs or self-referential closures without a stop-the-world GC, mark the non-inductive nominal type `cyclic type Node { ... }` and construct mutually recursive bindings inside `rec { let a = ...; let b = ...; a }`. `cyclic type` keeps strict positivity, cannot subtype a non-cyclic base via `<:`, yields no structural `decreases` evidence for `->` traversal, and is excluded from `Path` (Kan) and `Ref[A]` (`Id`/`~=` still works). Each `rec` cyclic dependency component is condensed into a single externally reference-counted SCC block reclaimed deterministically when its external RC drops to zero.
   - Integer `/` and `%` require `Int.NonZero` (`Int when Int.is_nonzero(self)`). Guard with `if Int.is_nonzero(y) { x / y } else { ... }` or accept `erased ok: when (Int.is_nonzero(y))`. Direct proof inputs are tried in declaration order; supply `valid` explicitly if the choice matters. `W_UNUSED_EVIDENCE` flags unconsumed proofs; `W_STRICT_CONDITION` warns when a later effect runs even if an earlier tuple condition fails.
   - `match` guards use `when`, not `if` (`let x when Int.is_nonzero(x) => n / x`). Only unguarded arms count for coverage; only successful guards supply evidence.
   - `let P = e;` requires an exhaustive pattern; use `if P = e { ... } else { ... }` or `match e { ... }` for fallible patterns. Always write `let` on new pattern binders (`Option.Some { value: let x } => x`).
4. **Tuples are data, not control flow.**
   - `if a(), b()` and `if (a(), b())` both evaluate the entire tuple once, left to right, just like `let p = (a(), b()); if p`. Use nested `if` or a `match` guard when a second call must be conditional or depends on an earlier pattern binding.
5. **Proofs and erasure.**
   - Use `~=` for propositional identity (`Id`) and `~~` for cubical paths (`Path`, introduced with `@i => ...` and projected with `p@0` / `p@1` / `p@i`).
   - Mark proof-only parameters and record fields `erased` so they occupy zero runtime slots while still being checked (effectful arguments still evaluate once in source order).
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
| Non-structural recursion inside `->` | Provide `decreases expr`, use `Nat.induct` / `List.induct` / `Int.induct`, or move to `~>`. |
| Expecting `pub fn` to unfold in another module's proof | Mark transparent definitions `pub open fn` / `pub open static`, or prove via exported laws. |
| `if a == b` expecting `x ~= y` evidence | `==` returns `Bool`; use `if 0 = x` for pattern evidence or `Id` / `Path` proofs for `~=` / `~~`. |
| Expecting `x + 0 ~= x` by `refl(x)` | Open integer addition only reduces on known signs; prove by `Int.induct` + `Nat.induct`. |
| Legacy v0 `uses [Effect]`, `perform`, `I64`, `?hole` | Current Spore uses `->`/`~>`/`-[p]->`, `Int`, `@{}` explicit holes, and Platform / `task.Task`. |

## References

Read on demand when debugging or designing larger modules:

- [references/cli-and-packages.md](references/cli-and-packages.md) — `spore.toml`, lockfiles, `# /// script`, `spx`, trusted publishing, local caches, and `HoleReport v1`.
- [references/architecture.md](references/architecture.md) — layering pure core, refinements, tasks, state machines, Platform hosts, and practical engineering boundaries.
- [references/proving.md](references/proving.md) — term-mode proof patterns, `Bool`/branch reduction workarounds, cubical path boundaries, and induction recipes.
- [references/errors.md](references/errors.md) — compiler diagnostic codes, root causes, and exact fixes.
- [references/stdlib.md](references/stdlib.md) — `builtin`, `numeric`, `os`, and `task` APIs, inductors, and path bridges.
