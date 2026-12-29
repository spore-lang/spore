# Proving in Spore

Read this guide when writing or repairing proofs, algebraic laws, refinements, inductive arguments, cubical paths, or stuck `@{}` proof holes in Spore.

For diagnostic code lookups see [errors.md](errors.md); for exact built-in eliminator signatures see [stdlib.md](stdlib.md) or run `spore doc <symbol>` (for example, `spore doc Id.induct` or `spore doc Nat.induct`).

## 1. Mental Model: Term-Mode and Hole-Driven

Spore is **not** a tactic prover (no `simp`, `omega`, `ring`, or `aesop`) and **not** an SMT-backed verifier (no Z3). Every proof is an ordinary pure total (`->`) term checked directly by `sporec-typeck`.

Recommended loop for a non-trivial proof:

1. **Freeze the specification first:** write the exact function, `static`, `method`, or `property` signature and keep the body as `@{}`.
2. **Inspect the HoleReport v1:** run `spore check --json <path>` and read `diagnostics[].hole` (`id`, `expected_type`, `bindings`, `evidence`, `related_signatures`). Remember checking stops at the first error, and `_` does not receive a hole ID.
3. **Preview candidate terms safely:** run `spore check-fill <path> --hole <id> --expr '<term>'`. This checks one expression in memory without modifying files. Only apply (`--apply`) after verifying the diff and obtaining author approval.
4. **Never weaken the specification to pass:** leaving signatures, preconditions, and law statements untouched is mandatory. A tautology like `grow(n) ~= grow(n)` checks trivially by `refl` without proving the intended property.

## 2. Equality and Cubical Paths (`~=` vs `~~`)

| Construct | Introduction / Elimination | Notes |
| --- | --- | --- |
| Propositional equality `x ~= y` (`Id`) | `refl(x)`, `Id.induct`, `Id.transport`, `Id.reverse`, `Id.compose`, `Id.map`, `Id.by_uniqueness`, `Id.to_path`, `funext` (`Id.funext`) | `Id.induct` and `Id.transport` reduce definitionally on `refl`. Use `Id.is_prop` / `Id.is_set` for identity uniqueness (not implicit). |
| Cubical path `x ~~ y` (`Path`) | `@i => expr`, `p@0`, `p@1`, `p@i`, `Path.refl`, `Path.induct`, `Path.transport`, `Path.reverse`, `Path.compose`, `Path.map`, `Path.by_uniqueness`, `Path.to_id`, `Path.funext` | Use `Path.induct_refl` and `Path.transport_refl` for reflexivity witnesses. `is_contr`, `is_prop`, and `is_set` use paths. |

**`non_kan_carrier` boundary:** cubical paths and path eliminators require a Kan carrier. Types containing `Ref`, `HostHandle`, `~>`, unresolved purity, opaque definitions, or recursive families with changing indices cannot serve as Kan carriers. Keep data and laws inside pure `->` types.

## 3. Zero-Cost Proofs (`erased` and `when`)

- Mark proof-only parameters and record fields `erased` so they are checked before erasure and occupy zero runtime slots.
- Effectful arguments passed to `erased` parameters still execute once in source order — erasure does not excuse skipping side effects.
- `when (cond)` refines types (for example `Int.NonZero = Int when Int.is_nonzero(self)`) and captures branch evidence. Keep subjects stable in a `let` binding so test evidence and downstream uses refer to the exact same value.
- `match` guards use `when`, not `if`: only unguarded patterns count toward exhaustiveness, and only successful guards supply evidence.

## 4. Verified Proof Pitfalls and Workarounds

| Pitfall | Why it fails | Exact workaround |
| --- | --- | --- |
| `flag == false`, `a && b`, `a \|\| b`, `!a` | `overload same` covers `Int`, `Nat`, and `Str` only (preloaded `builtin`), and `Bool` has no infix logical operators. | Define `fn not(b: Bool) -> Bool { if b { false } else { true } }` and write comma conjunctions `if a, b { true } else { false }`. |
| `if h: cond` does not rewrite compound `cond` inside unfolded calls | Branching records `env.facts`: bare local `Bool` variables substitute through unfolded definitions (so `if h: flag` does reduce `flag`), and a top-level call or field selection can match directly, but compound expressions or calls (such as `x > 0` or `pred(x)`) are not substituted inside unfolded function bodies. | Split the decision kernel into `fn kernel_from_flags(flag: Bool, ...) -> Bool` and branch on or apply `Bool.induct` to the concrete `Bool` parameter to trigger definitional reduction. |
| `else { match h {} }` fails with `non_exhaustive` | In the `else` branch of `if h: cond`, `h` has type `when (cond) -> Empty`, not `Empty`. | Apply the positive evidence first: `match h(proof) {}`. |
| `refl(false)` fails on a nested `if` with symbolic `Int` comparison | Guard order controls definitional reduction when a constant/known branch sits behind a symbolic guard. | Put constant/known-value guards *before* symbolic `Int` comparisons so the known branch collapses first. |
| `refl(x)` fails on an imported `pub fn` or `pub static` | Cross-module definitions are opaque by default (`pub` exposes the name only). | Mark transparent definitions and their unfolding helpers `open` (`pub open fn`, `open fn`), or use exported theorems/laws instead of unfolding internals. |
| `refl(x)` fails on `x + 0 ~= x` | Open integer addition only reduces on known signs. | Prove propositionally with `Int.induct` and `Nat.induct` instead of `refl`. |
| Non-structural recursion rejected inside `->` | Pure functions must terminate. | Recurse structurally on an inductive parameter, use `Bool.induct` / `Nat.induct` / `Int.induct` / `List.induct` / `Either.induct` / `WellFoundedTree.induct`, or attach an explicit `decreases expr` measure. |
| `if a == b` expected to give `a ~= b` | `==` returns `Bool`, not `Id` evidence. | Use pattern matching (`if 0 = x`) for `when` evidence, or construct an explicit `~=` / `~~` proof. |

## 5. Minimal Verified Proof Recipes

### Helper Split + `Bool.induct` (When `if h: cond` Will Not Reduce)

When a function checks several Boolean predicates, separate the Boolean combination into a pure flag helper so `Bool.induct` forces reduction on each branch:

```spore
fn allow_from_flags(in_range: Bool, blocked: Bool) -> Bool {
    if blocked { false } else { in_range }
}

pub fn allow_window(start: Int, end: Int, blocked: Bool) -> Bool {
    let in_range = if start >= 0, start < end { true } else { false };
    allow_from_flags(in_range, blocked)
}

pub fn proof_blocked_rejected(start: Int, end: Int) -> (
    allow_window(start, end, true) ~= false
) {
    refl(false)
}

pub fn proof_empty_range_rejected(blocked: Bool) -> (
    allow_from_flags(false, blocked) ~= false
) {
    Bool.induct(
        b => (allow_from_flags(false, b) ~= false),
        refl(false),
        refl(false),
        blocked
    )
}
```

### Eliminating Contradictions in `else` Branches (`match h(proof) {}`)

When a caller already holds positive evidence `proof: when (cond)`, pass it to the negated binder `h: when (cond) -> Empty` before eliminating `Empty`. For a bare local `Bool` like `flag`, branching substitutes `flag` via `env.facts` in the `then` branch so `refl(true)` succeeds directly:

```spore
pub fn require_flag(flag: Bool, erased proof: when (flag)) -> (flag ~= true) {
    if h: flag {
        refl(true)
    } else {
        match h(proof) {}
    }
}
```

### Guard Ordering for Clean `refl(false)` Universal Rejection

Place constant-known flags before symbolic `Int` comparisons so universal rejection laws reduce directly:

```spore
pub fn guard_allowed(enabled: Bool, mode: Int, limit: Int) -> Bool {
    if enabled {
        if mode == 2 { false } else { limit > 0 }
    } else {
        false
    }
}

pub fn proof_disabled_always_rejected(mode: Int, limit: Int) -> (
    guard_allowed(false, mode, limit) ~= false
) {
    refl(false)
}

pub fn proof_mode_two_always_rejected(enabled: Bool, limit: Int) -> (
    guard_allowed(enabled, 2, limit) ~= false
) {
    Bool.induct(
        e => (guard_allowed(e, 2, limit) ~= false),
        refl(false),
        refl(false),
        enabled
    )
}
```

## 6. Checking Proofs and Quick Checklist

- Run `spore check --json <file.sp>` to check all proofs, purity boundaries, termination measures, and erasure constraints.
- Use `spore doc <symbol>` to confirm exact argument order for `Id.induct`, `Path.induct`, `Int.induct`, `Nat.induct`, `List.induct`, `Either.induct`, and `WellFoundedTree.induct`.
- Keep proofs honest: check `git diff` to confirm signatures, `when` preconditions, and theorem statements were not weakened while filling `@{}` holes.
