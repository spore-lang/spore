# Structuring Spore Programs

Spore rewards pushing logic down into the purest layer that can express it and confining runtime I/O to a thin, explicit edge.

## Four-Layer Architecture

| Layer | Arrow | What belongs here | How to verify |
| --- | --- | --- | --- |
| 1. Pure domain core | `->` | Data types, `cases`, total transforms, `when` refinements, `erased` invariants, `~=` / `~~` proofs | `spore check` + compile-time `static ok: ... = refl(...);` |
| 2. Pure protocol & orchestration | `->` | `task.Task[Req, Reply, A]`, `task.Cleanup`, `task.Machine` state transitions, `task { ... }` / `await` | `spore check` + `Machine.simulate` in pure tests |
| 3. Runtime glue & capabilities | `~>` | `Ref` accumulators, `task.run(driver, entry)`, explicit capability records (`os.FileRead`, mock `Driver`) | `spore run` with deterministic in-memory `Driver` |
| 4. Platform boundary | `~>` | `spore.toml` platform contract, pure `connect(app)` adapter, private native host declarations, `HostHandle` leases | `spore check spore.toml` + `spore run spore.toml -- ...` |

## 1. Keep Core Logic Pure (`->`) and Total

Write domain models with nominal `type` + `cases`, encode invariants in `when` refinements or `erased field` laws, and avoid `Ref` or host operations in core modules:

```spore
type NonEmpty[A: Type@<0>] {
    pub field head: A;
    pub field tail: List[A];

    pub method length() -> Int {
        1 + List.induct[A](_ => Int, 0, (_, _, acc) => 1 + acc, self.tail)
    }
}

static sample = NonEmpty[Int] { head: 10, tail: [20, 30] };
static check_len: sample.length() ~= 3 = refl(3);
```

When a combinator calls user code that might be pure or effectful, make it purity-polymorphic (`[p: Purity]` and `-[p]->`) instead of forcing `~>`:

```spore
fn apply_twice[A: Type@<0>, p: Purity](f: A -[p]-> A, x: A) -[p]-> A {
    f(f(x))
}
```

## 2. Separate Task Description from Task Execution

Keep asynchronous workflows pure (`->`) by returning `task.Task[Req, Reply, A]` and modeling every resource lifetime with `task.Task.with_resource`:

- Define a closed `Request` enum (`cases`) and a dependent `fn Reply(q: Request) -> Type`.
- Pair every acquisition with an uninterruptible `task.Cleanup` release so cancellation in `Task.race` or `Task.all` always unwinds in LIFO order before any continuation runs.
- Use `Task.request_then` when an earlier task stage computes and returns a subsequent `Task` plan (see [../../../examples/plan.sp](../../../examples/plan.sp)).
- For event-driven state loops, model transitions as a pure `task.Machine` and validate them with `task.Machine.simulate` before connecting `task.run_machine`.

## 3. Isolate Host Access Behind a Platform

In multi-file applications:

1. Declare `[project].platform`, `entry`, and `binding` in the application's `spore.toml`.
2. Keep the Platform's native operations in its private host module (`native.sp`), exposing only checked safe APIs in `exposes` and wiring the entry point through a pure `connect(app)` adapter (`bridge.sp`).
3. Represent host-owned resources with `HostHandle` and check `HandleResult.StaleHandle {}` at call sites so expired or closed resources can never crash or silently misbehave (see [../../../examples/services/src/main.sp](../../../examples/services/src/main.sp)).
4. Test applications deterministically by swapping in a pure Spore `task.Driver` or mock capability record before running against the real host.

## 4. Practical Engineering Boundaries

Keep architectural expectations aligned with what the current toolchain implements:

- **Standard library scope:** The bundled standard library ships three experimental modules (`builtin`, `os`, `task`); `basic-cli` is a separate platform package. Built-in `Str` provides `Str.same` and `Str.scalars` without built-in decimal parsing/formatting or JSON, YAML, HTTP, or SQLite modules. For local format-parsing examples written in Spore, inspect `examples/formats` inside the repository.
- **`basic-cli` write helpers:** Check exact helper return signatures in the `basic-cli` package source (`spore doc` covers the bundled standard library only, not external platform packages) before chaining calls. When combining a `WriteResult`-returning call with a `Bool`-returning helper inside `if`, wrap `WriteResult` in a small `~> Bool` adapter that explicitly matches `WriteResult.Written {}` and `WriteResult.Failed { ... }`.
- **Arithmetic & native backend limits:** `Int` is arbitrary-precision (BigInt) and loops are expressed recursively, so scalar integer loops run slower than fixed-width machine integers. Default `spore build` targets a prelinked managed runtime with a fixed 4 MiB text reservation and no general aggregate C ABI or in-process FFI yet (the separate experimental `sporec build --object` backend supports pure first-order `Int`, `Bool`, and `Unit` only). For high-frequency calls from another language, avoid per-call subprocess forks; batch inputs/outputs or use Spore as an offline verification oracle (`spore-verify`).
- **Package cache consistency:** Keep `SPORE_HOME` and `HOME` consistent between `spore fetch --locked` and subsequent `spore check`/`spore build` runs so cached packages (stored under `$SPORE_HOME`, defaulting to `$HOME/.spore`) resolve cleanly; native build caching is configured separately via `SPORE_NATIVE_CACHE`.
