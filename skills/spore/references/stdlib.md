# Core Standard Library Reference

The compiler bundles the following modules.

- **`builtin`** — preloaded automatically in every module (no `import` needed).
- **`bytes`** — opt-in via `import bytes;`.
- **`numeric`** — opt-in via `import numeric;`.
- **`os`** — opt-in via `import os;`.
- **`task`** — opt-in via `import task;`.

Use `spore doc Id.induct` to check a declaration and its examples, `spore doc -f json` for the installed public index, or `spore doc -l zh-Hans -f html -o stdlib.html` for a searchable offline manual. Expected results are not implementation observations.

Ordinary definitions unfold within their module. Across modules, `pub` controls names and `open` allows a `fn` or `static` definition to unfold in proofs. Each step needs its own permission: `Array.from_list` uses private `open` helpers, so `refl` can check a known index without making `Array.lookup` callable. An alias cannot unlock a closed definition. Use exported laws such as `List.fold_left_append` for arbitrary inputs.

## `builtin` (Preloaded)

### Numbers and Order

- `Int` — arbitrary-precision mathematical integers.
  - Introductions: integer literals (`0`, `42`, `-7`), `Int.of_nat(n: Nat)`, `Int.neg_succ(n: Nat)` (`-(n + 1)`).
  - Eliminator: `Int.induct(C, nonnegative, negative, x)`.
  - Arithmetic & order: `+`, `-`, `*`, `==`, `!=`, `<`, `<=`, `>`, `>=` (bound to `Int.add`, `Int.subtract`, `Int.multiply`, `Int.same`, `Int.lt`, `Int.le`, `Int.gt`, `Int.ge`, prefix `-` to `Int.negate`).
  - Safe Euclidean division: `Int.is_nonzero(x: Int) -> Bool`, `Int.NonZero = Int when Int.is_nonzero(self)`, `x / y` (`Int.divide`), `x % y` (`Int.remainder` — always nonnegative, `0 <= r < abs(y)`).
  - Constructive bound lemmas: `Int.succ_nonneg`, `Int.succ_lt_succ`, `Int.add_one_le_of_lt`.
- `Nat` — unary natural numbers (`Nat.Zero {}`, `Nat.Succ { previous: n }`).
  - Eliminator: `Nat.induct(C, zero, step, n)`.
  - Operations: `Nat.plus`, `Nat.multiply`, `Nat.le`, `Nat.lt`, `Nat.ge`, `Nat.gt`, `Nat.same` (also overloaded on `+`, `*`, `==`, `!=`, `<`, `<=`, `>`, `>=`).
- `Rat` represents exact rational numbers. A decimal literal such as `0.25` has type `Rat`. Use `Rat.of_pair` with a nonzero denominator, `Rat.divide` with a `Rat.NonZero` divisor, and `Rat.floor`, `Rat.ceil` or `Rat.trunc` for integer results.

### Core Data Types

- `Unit` (type `(:)`, value `()`), `Empty` (`match e {}`).
- `Bool` (`true` = `Bool.True {}`, `false` = `Bool.False {}`, default match `Bool.True {}`, `Bool.induct`).
- `Byte` is an alias for `numeric.U8`. Host channels carry `List[Byte]` without text conversion.
- `ByteArray` is an immutable byte sequence. Its pure operations reduce at compile time. `ByteArray.slice(b, offset, length)` returns `Option[ByteArray]`. All offsets start at zero in the current slice, even for nested slices. Use `ByteArray.compact` when a small slice will outlive a large input.
- `ByteArray.set` changes one byte. `ByteArray.write(dst, offset, src)` takes two arrays and replaces exactly `ByteArray.length(src)` bytes. Both return `Option[ByteArray]`. The original bytes remain observable through any aliases. The runtime can reuse storage on the last use.
- Build with `new`, `from_list`, `push` or `append`. Inspect with `length`, `get` or `same`. Convert with `ByteArray.to_list` when an API such as the platform byte channel requires `List[Byte]`.
- `Scalar` is a Unicode scalar value. `Scalar.to_int(c)` returns the code point. `Scalar.try_from_int(n)` returns `Option[Scalar]` and rejects surrogate code points.
- `Str.scalars(text)` returns `List[Scalar]`. `Str.from_scalars(xs)` reverses the conversion. `Str.same` compares scalar sequences without normalization.
- `Option[A]` has variants `Option[A].Some { value: x }` and `Option[A].None {}`.
- `List[A]` — `List[A].Empty {}` (or `[]`), `List[A].Item { value: x, rest: xs }` (or `[x, y]`), `List.induct`.
  - `List.length[A](xs)` returns `Int`. `List.every[A](xs, test)` stops at the first failure and accepts the empty list.
  - `List.fold_left[A, S](step, initial, xs)` takes a pure `(S, A) -> S` step. `List.fold_right[A, S]` takes `(A, S) -> S`.
  - `List.fold_left_append[A, S](step, initial, xs, ys)` proves that folding over `List.append[A](xs, ys)` equals carrying the state from `xs` into `ys`.
- `Array[A]` — `Array.from_list[A](xs)` preserves order. Use `a.length` and `a.get_or(index, fallback)` for zero-based reads. Both arguments are evaluated before the call.
- `Either[A, B]` — `Either[A, B].Left { value: a }`, `Either[A, B].Right { value: b }`, `Either.induct`.
- `WellFoundedTree[A, B]` — well-founded trees `WellFoundedTree[A, B].Node { label: a, children: f }`, `WellFoundedTree.induct`.

Use `match` directly for custom inductive types. The standard library supplies `induct` per family, not a universal function: `Nat.induct` passes the result for the predecessor, while `WellFoundedTree.induct` passes a function returning a result for each child index.

### Refinements, Identity, and Cubical Paths

- `Refined[A, P]` — underlying record for `A when cond`. Its `refines value;` rule projects to `A` and permits construction from `A` when the checker can supply the erased evidence. For projection alone use `as super = value;`. A witness default only applies to explicit construction.
- `Id[A, x, y]` (infix `x ~= y`) — `Id.refl(x)` (alias `refl`), `Id.induct`, `Id.transport`, `Id.reverse`, `Id.compose`, `Id.map`, `Id.by_uniqueness`, `Id.to_path`.
- `Path[A, x, y]` (infix `x ~~ y`) — `@i => expr`, projection `p@i`, `Path.refl`, `Path.induct`, `Path.transport`, `Path.reverse`, `Path.compose`, `Path.map`, `Path.by_uniqueness`, `Path.to_id`.
- `Id.induct` and `Id.transport` reduce on reflexivity. Use `Path.induct_refl` and `Path.transport_refl` for the corresponding path witnesses.
- `is_contr(A)`, `is_prop(A)` and `is_set(A)` use paths. `Id.is_prop(A)` and `Id.is_set(A)` use identity proofs; neither kind of uniqueness is implicit.
- `Id.funext` (also `funext`) and `Path.funext` turn pointwise identities and paths into equality of pure functions. `Id.pointwise(p)(x)` and `Path.pointwise(p)(x)` go the other way at input `x`.

### Mutable State and Host Handles (`~>` Primitives)

Runtime effectful primitives converge to two orthogonal types, both excluded from Kan carriers:

- `Ref[A]` — in-language runtime mutable cell (`~>` only):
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

## `numeric` (`import numeric;`)

- Fixed-width integers have 8, 16, 32 or 64 bits. Use explicit suffixes such as `255u8` and `-1i32`.
- Pick the overflow behavior at the call site. For `255u8` plus `1u8`, `numeric.U8.add_sat` returns `255u8`, `numeric.U8.add_wrap` returns `0u8`, and `numeric.U8.add_checked` returns `None`.
- `numeric.U8.to_int` converts a byte to an exact integer. `numeric.U8.try_from_int` returns `Option[numeric.U8]`.
- `numeric.F32` and `numeric.F64` hold IEEE 754 values. Use `0.25f32` or `0.25f64` for a floating-point literal.
  - `bits` and `from_bits` use `numeric.U32` or `numeric.U64` and preserve signed zeros and NaN payloads. Arithmetic produces a canonical quiet NaN for a NaN result.
  - `numeric.F32.from_f64` rounds to nearest with ties to even. Use `from_f64_down` and `from_f64_up` for outward bounds. Widen with `numeric.F64.from_f32`.
  - `same`, `lt` and `le` return false for a NaN operand. Both zeros compare equal. Use a runtime guard for comparison evidence. The identity type `~=` is separate from IEEE comparison.

## `bytes` (`import bytes;`)

Pure `pub open fn` little-endian (`_le`) and big-endian (`_be`) wire codecs over `ByteArray` and `numeric` fixed-width values (`->`, compile-time reducible):

- Integer codecs: `read_u16_le`, `write_u16_le`, `read_u16_be`, `write_u16_be`, `read_u32_le`, `write_u32_le`, `read_u32_be`, `write_u32_be`, `read_u64_le`, `write_u64_le`, `read_u64_be`, `write_u64_be`.
- IEEE 754 float codecs: `read_f32_le`, `write_f32_le`, `read_f32_be`, `write_f32_be`, `read_f64_le`, `write_f64_le`, `read_f64_be`, `write_f64_be`.
- Read and write directly on the array or slice, including at unaligned offsets. Reads return `Option[T]` and writes return `Option[ByteArray]`. Both return `None` if the entire word does not fit. Float codecs preserve the exact bits, including NaN payloads and signed zero.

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
