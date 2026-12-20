# Core Standard Library Reference

Spore provides three built-in core standard library modules:

- **`builtin`** — preloaded automatically in every module (no `import` needed).
- **`os`** — opt-in via `import os;`.
- **`task`** — opt-in via `import task;`.

Use `spore doc Id.inductor` to check a declaration and its examples, `spore doc -f json` for the installed public index, or `spore doc -l zh-Hans -f html -o stdlib.html` for a searchable offline manual. Expected results are not implementation observations.

## `builtin` (Preloaded)

### Numbers and Order

- `Int` — arbitrary-precision mathematical integers.
  - Introductions: integer literals (`0`, `42`, `-7`), `Int.of_nat(n: Nat)`, `Int.neg_succ(n: Nat)` (`-(n + 1)`).
  - Eliminator: `Int.inductor(C, nonnegative, negative, x)`.
  - Arithmetic & order: `+`, `-`, `*`, `==`, `!=`, `<`, `<=`, `>`, `>=` (bound to `Int.add`, `Int.subtract`, `Int.multiply`, `Int.same`, `Int.lt`, `Int.le`, `Int.gt`, `Int.ge`, prefix `-` to `Int.negate`).
  - Safe Euclidean division: `Int.is_nonzero(x: Int) -> Bool`, `Int.NonZero = Int when Int.is_nonzero(self)`, `x / y` (`Int.divide`), `x % y` (`Int.remainder` — always nonnegative, `0 <= r < abs(y)`).
  - Constructive bound lemmas: `Int.succ_nonneg`, `Int.succ_lt_succ`, `Int.add_one_le_of_lt`.
- `Nat` — unary natural numbers (`Nat.Zero {}`, `Nat.Succ { previous: n }`).
  - Eliminator: `Nat.inductor(C, zero, step, n)`.
  - Operations: `Nat.plus`, `Nat.multiply`, `Nat.le`, `Nat.lt`, `Nat.ge`, `Nat.gt`, `Nat.same` (also overloaded on `+`, `*`, `==`, `!=`, `<`, `<=`, `>`, `>=`).

### Core Data Types

- `Unit` (type `(:)`, value `()`), `Empty` (`match e {}`).
- `Bool` (`true` = `Bool.True {}`, `false` = `Bool.False {}`, default match `Bool.True {}`, `Bool.inductor`).
- `Byte` — an `Int` refined to `0..=255`. Host channels carry `List[Byte]` without text conversion.
- `Str` — Unicode scalar sequences (`Str.same`, `Str.scalars(text: Str) -> List[Int]`).
- `List[A]` — `List[A].Empty {}` (or `[]`), `List[A].Item { value: x, rest: xs }` (or `[x, y]`), `List.inductor`.
  - `List.length[A](xs)` returns `Int`. `List.every[A](xs, test)` stops at the first failure and accepts the empty list.
  - `List.fold_left[A, S](step, initial, xs)` takes a pure `(S, A) -> S` step. `List.fold_right[A, S]` takes `(A, S) -> S`.
  - `List.fold_left_append[A, S](step, initial, xs, ys)` proves that folding over `List.append[A](xs, ys)` equals carrying the state from `xs` into `ys`.
- `Either[A, B]` — `Either[A, B].Left { value: a }`, `Either[A, B].Right { value: b }`, `Either.inductor`.
- `W[A, B]` — well-founded trees `W[A, B].Sup { label: a, children: f }`, `W.inductor`.

### Refinements, Identity, and Cubical Paths

- `Refined[A, P]` — underlying record for `A when cond`. Its `refines value;` rule projects to `A` and permits construction from `A` when the checker can supply the erased evidence. For projection alone use `as super = value;`. A witness default only applies to explicit construction.
- `Id[A, x, y]` (infix `x ~= y`) — `Id.refl(x)` (alias `refl`), `Id.inductor`, `symm`, `trans`, `cong`.
- `Path[A, x, y]` (infix `x ~~ y`) — `@i => expr`, endpoint projection `p@0` / `p@1` / `p@i`, `Path.refl`, `Path.inductor`, `path_transport`, `id_to_path`, `path_to_id`, `function_path_from_pointwise`, `funext`.

### Mutable State and Host Handles

- `Ref[A]` — runtime mutable cells (`~>` only):
  - `Ref.new[A](initial: A) ~> Ref[A]`
  - `Ref.get[A](cell: Ref[A]) ~> A`
  - `Ref.set[A](cell: Ref[A], value: A) ~> Unit`
- `HostHandle` — opaque host-issued resource token checked for owner, generation, and liveness.
- `HandleResult[A]` — `HandleResult[A].Ok { value: v }` or `HandleResult[A].StaleHandle {}`.

```spore
fn sum_list(xs: List[Int]) -> Int {
    List.fold_left[Int, Int](Int.add, 0, xs)
}

fn id_round_trip(n: Int) -> (n + 0 ~= n + 0) {
    refl(n + 0)
}
```

## `os` (`import os;`)

- `os.Byte` — compatibility alias for the preloaded `Byte` type.
- `os.encode_scalars(xs: List[Int]) -> Either[Int, List[os.Byte]]` — first invalid scalar index in `Left`, UTF-8 bytes in `Right`.
- `os.Path` — raw Unix byte paths:
  - `os.Path.from_text(text: Str) -> os.Path` (pure UTF-8 encoding via `Str.scalars`)
  - `path.is_absolute() -> Bool`
  - `os.Path.join(base: os.Path, relative: os.Path) -> os.Path`
- `os.Error` — `{ pub field reason: Str; }`.
- `os.Result[Value]` — `Ok { value }` / `Err { error }`, with `.map` and `.and_then`.
- `os.FileRead` — read-only Unix directory capability injected by `--allow-file-read` (or simulated in pure tests by constructing an `os.FileRead` record).

## `task` (`import task;`)

Pure descriptions (`->`) over request type `Req` and dependent reply family `Reply: Req -> Type`:

- `task.Cleanup[Req, Reply]` — uninterruptible cleanup sequence (`Done`, `Step`, `Cleanup.noop`, `Cleanup.request`, `Cleanup.then`).
- `task.Task[Req, Reply, A]` — well-founded task tree:
  - `Task.done[R, P, X](value)`
  - `Task.request[R, P](req)`
  - `Task.request_then[R, P, X](req, next)` — supports universe-lifting continuations (e.g., returning a staged `Task`)
  - `Task.bind`, `Task.map`, `Task.with_resource(acquire, use, release)`, `Task.race(left, right)`, `Task.all(items)`, `Task.sequence(items)`
  - Surface sugar: `task { let a = await t1; a + await t2 }` desugars to pure `Task` construction.
- `task.Machine[S, Event, Command]` — pure state machine (`initial`, `update: (S, Event) -> (: S, : List[Command])`), testable purely with `Machine.step` and `Machine.simulate`, and run at `~>` with `task.run_machine`.
- `task.Driver[Req, Reply]` & `task.run(driver, entry)`:
  - Executor issues single-use `task.Ticket[Req, Reply]` values (`ticket.request`, `ticket.same(other)`).
  - `driver.submit: Ticket[Req, Reply] ~> Unit` and `driver.submit_cleanup: Ticket[Req, Reply] ~> Unit`.
  - `driver.poll: () ~> Poll[Req, Reply]` and `driver.wait_any: () ~> Poll[Req, Reply]` (`Poll.Pending {}` or `Poll.Ready { completed }`).
  - `driver.cancel: (ticket: Ticket[Req, Reply]) ~> CancelOutcome[Req, Reply, ticket.request]` (`Cancelled {}` or `AlreadyCompleted { reply }`).

```spore
import task;

fn pure_add() -> task.Task[Int, _ => Int, Int] {
    task {
        let a = await task.Task.done[Int, _ => Int, Int](20);
        let b = await task.Task.done[Int, _ => Int, Int](21);
        a + b
    }
}
```
