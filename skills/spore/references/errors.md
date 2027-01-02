# Spore Diagnostic Reference

Use `spore check --json <file>` to obtain exact diagnostic codes and byte spans. Below are the most common codes emitted by `sporec-parser` and `sporec-typeck` and how to resolve them.

## Syntax and Imports

### `parse_error`

- **Common causes:**
  - Dotted or aliased import (`import os.Path;` or `import task as t;`). Use `import os;` and qualify at use sites.
  - Missing `{}` on zero-field constructor (`Nat.Zero` instead of `Nat.Zero {}`).
  - Missing `let` in a pattern binder (`Some { value: x }` instead of `Some { value: let x }`).
  - Missing `else` branch on `if`. Every `if` is an expression and requires an `else`.
  - Block string `"""` interior line indented less than the closing `"""`.
- **Fix:** Correct surface syntax and re-run `spore format --check`.

### `invalid_import`

- **Cause:** Importing a module that does not exist in the package or directory, or trying to import a Platform's private host module from an application.
- **Fix:** Check spelling, verify the sibling `<name>.sp` file exists, or use a module listed in the Platform's `exposes`.

### `operator_grouping`

- **Cause:** Chaining non-associative operators (e.g., `a == b == c` or `a < b < c`) or operators with conflicting fixities at the same precedence.
- **Fix:** Add explicit parentheses: `(a < b)` or combine conditions with tuple matching `if a < b, b < c { ... } else { ... }`.

## Types, Refinements, and Conversion

### `type_mismatch`

- **Common causes:**
  - Expected `Int.NonZero` (for `/` or `%`) when given a bare `Int` without evidence in scope.
  - Expected a definitional equality `refl(...)` that does not reduce on open variables (e.g., `x + 0 ~= x`, `Int.is_nonzero(Int.neg_succ(x)) ~= true`, or `Int.induct(_ => Int, Int.of_nat, Int.neg_succ, x) ~= x`).
  - Expected an imported `pub fn` or `pub static` to unfold across module boundaries when it (or a helper it calls) is not marked `open`.
  - Passing a tuple value `(Int, Int)` where a tuple type `(: Int, : Int)` is required.
- **Fixes:**
  - For division: wrap with `if Int.is_nonzero(d) { x / d } else { fallback }` or accept `erased h: when (Int.is_nonzero(d))`.
  - For open arithmetic equalities: prove propositionally with `Int.induct` / `Nat.induct` instead of bare `refl`.
  - For cross-module opacity: mark intentionally transparent definitions `pub open fn` / `pub open static` (along with any private helpers they unfold through), or prove against exported laws instead of unfolding internals.
  - Keep `when` / `if` subjects stable (bind to a `let` once before testing and using) so evidence attaches to the same value.

### `cyclic_inference` / `missing_type`

- **Cause:** Omitted generic arguments or lambda parameter types cannot be determined uniquely from usage context.
- **Fix:** Supply explicit `[T]` type arguments (e.g., `task.Task.done[Req, Reply, Int](v)` or `List[Int].Empty {}`) or annotate parameter/return types.

### `universe_mismatch` / `level_arity` / `unknown_level`

- **Cause:** Non-cumulative universe levels do not match (`Type@<0>` vs `Type@<1>`), or wrong number of `@<...>` level arguments.
- **Fix:** Parameterize declarations with `@<u>` / `@<u, v>` (e.g., `fn@<u> id[A: Type@<u>](x: A) -> A`), or use `Task.request_then` when a continuation returns a value at a higher universe level than the request/reply.

## Purity, Tasks, and Termination

### `purity_mismatch` / `invalid_purity` / `recursive_purity`

- **Common causes:**
  - Calling `Ref.new`, `Ref.get`, `Ref.set`, `task.run`, or a Platform host operation inside a pure `->` function.
  - Using `Purity`, `Pure`, or `Runtime` as a runtime value or field type instead of in `[p: Purity]` and `-[p]->`.
  - Writing a recursive function in `->` without a proved decreasing measure.
- **Fixes:**
  - Change `->` to `~>` for runtime/effectful functions, or abstract over `[p: Purity]` with `-[p]->` for higher-order combinators.
  - For pure recursion, recurse structurally on an inductive parameter (or use `Nat.induct` / `List.induct` / `WellFoundedTree.induct`), or add `decreases measure_expr`.

### `expected_task`

- **Cause:** Using `await expr` outside a `task { ... }` block, inside a closure nested within `task { ... }`, or on a value whose type is not `task.Task[Req, Reply, A]`.
- **Fix:** Ensure `await` sits directly in the `task { ... }` block and its operand has type `task.Task[Req, Reply, A]` sharing the block's `Req` and `Reply`.

## Patterns, Visibility, and Erasure

### `pattern_type` / `pattern_arity` / `case_index`

- **Cause:** Matching a value against an unrelated type, wrong tuple arity, a subtype not exposed in `cases`, or an indexed case whose index conflicts with the scrutinee.
- **Fix:** Match only on constructors in the scrutinee's public `cases` view, include `{ ... }` when ignoring remaining fields, and verify tuple arity.

### `erased_judgment`

- **Cause:** Reading an `erased` parameter or `erased field` in a runtime computation (outside types, indices, and other `erased` positions), or trying to discharge a runtime safety precondition (such as `Int.NonZero`) using an `axiom`.
- **Fix:** Keep `erased` values strictly in type annotations, `when` evidence, and other `erased` arguments; discharge division/bounds preconditions with constructive checks or proofs.

### `private_member` / `unknown_member` / `visibility_mismatch` / `receiver_shadow`

- **Cause:** Accessing a field, method, or function without `pub` from outside its declaring type/module, lowering visibility when specializing a member, mixing up type-owned vs. instance-owned member access, or shadowing an enclosing receiver/owner name with a member generic parameter.
- **Fix:** Mark exported fields, functions, and methods `pub`, qualify type-owned members on the type (and instance members on values), and rename colliding generic parameters.

### `W_UNUSED_EVIDENCE` / `W_STRICT_CONDITION` (Warnings)

- **Cause:** `W_UNUSED_EVIDENCE` flags a supplied direct proof input that was not consumed; `W_STRICT_CONDITION` warns when a later component of a tuple condition (`if a(), b()`) still executes its effect even if an earlier component evaluates to `false`.
- **Fix:** Remove unused proof arguments (or supply `valid` explicitly when ordering matters), and rewrite conditional effects with nested `if` or `match` guards.

## Dimensions and Platforms

### `non_kan_carrier`

- **Cause:** The checker cannot establish Kan structure for a path or dimension carrier or for a path eliminator's target. Check stored fields and nested arrows for `Ref`, `HostHandle`, `~>`, `cyclic type`, or unresolved purity. An opaque type or a recursive family with changing indices can also prevent a structural check.
- **Fix:** Use ordinary identity (`~=`, `refl`, `Id.induct`) for these types. If you need a path, take it between pure results instead.

### `non_acyclic_ref`

- **Cause:** `Ref.new` or `Ref[A]` was given a type `A` containing a non-inductive `cyclic type`, another `Ref`, a `Path`, or a function/closure whose captures cannot be proven acyclic.
- **Fix:** Keep `Ref[A]` for acyclic data only; construct explicit cyclic object graphs with `cyclic type` and `rec { ... }`.

### `non_cyclic_rec` / `rec_early_read` / `rec_alias_cycle` / `rec_escape` / `rec_annotation` / `cyclic_subtype`

- **Causes:**
  - `rec_early_read`: A `rec { ... }` initializer observed (projected a field, matched, or called) an unsealed recursive binding before the block finished.
  - `rec_alias_cycle`: Recursive bindings in `rec` alias one another with no constructed value (`let a: Node = b; let b: Node = a;`).
  - `rec_escape`: A nested `rec` tried to publish an unsealed binding owned by an enclosing `rec`.
  - `rec_annotation`: Could not infer a finite type for a recursive binding in `rec` (for example `let x = x;`).
  - `non_cyclic_rec`: A cycle in `rec` involves a plain non-`cyclic` `type` or consists solely of closures without at least one `cyclic type`.
  - `cyclic_subtype`: A `cyclic type` inherited from a non-cyclic parent via `<:`.
- **Fixes:** Add explicit `cyclic type` on non-inductive graph nodes, annotate recursive binders with finite types, store unfinished bindings only inside constructors/tuples/lists/closures until `rec { ... }` finishes, and add explicit fuel (`Nat`) or `decreases` when traversing cyclic graphs in `->`.

### `not_cube` / `dimension_arity` / `duplicate_dimension`

- **Cause:** Applying `@i` projection to a non-path value, mismatching dimension binder count, or repeating a dimension variable name.
- **Fix:** Bind fresh dimension variables (`@i => ...`, `@(i, j) => ...`) and project paths with `p@0`, `p@1`, or `p@i`.

### `platform_entry` / `platform_abi`

- **Cause:** Application entry binding does not match the Platform's `connect(app)` parameter type, or a hosted native declaration uses an unsupported ABI type or non-runtime (`->`) arrow.
- **Fix:** Match `connect`'s expected signature in `[project].binding` and ensure all hosted native operations are monomorphic `pub fn ... ~> ...` using supported ABI types (`Unit`, `Bool`, `Int`, `Str`, `List[Str]`, `List[os.Byte]`, `HostHandle`, `HandleResult[...]`).
