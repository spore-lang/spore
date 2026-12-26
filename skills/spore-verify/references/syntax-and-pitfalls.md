# Spore Pure-Kernel Syntax Card & Pitfalls

Load this reference on demand when authoring standalone `.sp` verification contracts, running `scripts/spore_check.sh`, or fixing `spore check` diagnostics.

## 1. Minimal Zero-Dependency Single-File Contract

This self-contained file requires no `spore.toml` and no network access. It passes `spore check`, `spore format --check`, and `spore test`:

```spore
pub type Mode {
    cases {
        Stream;
        Batch;
        Segment;
    }
}

fn not(b: Bool) -> Bool {
    if b { false } else { true }
}

# Pure decision kernel: flag mutual exclusion plus interval bounds.
fn valid_mode_flags(enable_tier: Bool, enable_virtual: Bool, span_ok: Bool) -> Bool {
    if enable_tier, enable_virtual { false } else { span_ok }
}

pub fn validate_span(start: Int, end: Int, max_len: Int) -> Bool {
    if start >= 0, start < end, end - start <= max_len { true } else { false }
}

pub fn validate_cfg(
    enable_tier: Bool,
    enable_virtual: Bool,
    start: Int,
    end: Int,
    max_len: Int
) -> Bool {
    valid_mode_flags(enable_tier, enable_virtual, validate_span(start, end, max_len))
}

# Zero-cost refined record carrying compile-time validity evidence.
pub type VerifiedSpan {
    pub field start: Int;
    pub field end: Int;
    pub field max_len: Int;
    pub erased field valid: when (validate_span(start, end, max_len));
}

# Universal law: enabling both mutually exclusive flags always rejects.
pub fn proof_flags_mutually_exclusive(start: Int, end: Int, max_len: Int) -> (
    validate_cfg(true, true, start, end, max_len) ~= false
) {
    refl(false)
}

fn test_span_boundaries() -> Bool {
    if validate_span(0, 10, 10),
    not(validate_span(0, 11, 10)),
    not(validate_span(5, 5, 10)),
    not(validate_span(-1, 5, 10)) { true } else { false }
}
```

## 2. Core Pure-Kernel Syntax Survival Card

- **`cases`:** exhaustive enums (`cases { A; B; }`, bare branch names with no `case` keyword).
- **Arrows:** `->` (pure, total, terminating kernel) vs. `~>` (runtime effects or general recursion) vs. `-[p]->` (purity polymorphic).
- **Pattern bindings:** always write `let` on new variables (`Option.Some { value: let x } => x`).
- **Zero-field constructors:** always include braces (`Option[Int].None {}`, `Nat.Zero {}`).
- **Tuple types:** always use colons (`(:)` for unit, `(: Int,)` for 1-tuple, `(: Int, : Int)` for pairs).
- **Division and remainder:** `/` and `%` require `Int.NonZero`; guard first with `if Int.is_nonzero(y) { x / y } else { ... }`.
- **Whole-module imports:** only `import os;` or `import task;` (no aliases or member imports); `builtin` is preloaded.
- **Refinements and proofs:** `when (cond)`, `erased` parameters/fields, propositional equality `~=` (`refl(...)`), and explicit holes `@{}` checked with `spore check-fill <file.sp> --hole <id> --expr '<candidate>'`.
- **Built-in symbol lookup:** run `spore doc <symbol>` (for example `spore doc Int.induct` or `spore doc List.fold_left_append`) when checking exact stdlib signatures.

## 3. Common Verification Pitfalls & Workarounds

| Pitfall | Avoid | Use instead |
| --- | --- | --- |
| `Bool` lacks `==`, `!=`, `&&`, `\|\|`, `!` | `flag == false`, `a && b`, `!c` | Define `fn not(b: Bool) -> Bool { if b { false } else { true } }` and use comma conjunction `if a, b, not(c) { true } else { false }` |
| `if h: cond` does not rewrite compound `cond` inside unfolded calls | Expecting `refl(...)` inside `if h: x > 0` or `if h: pred(x)` to reduce nested calls (only bare local `Bool` variables substitute through unfolded definitions) | Split out `fn kernel_from_flags(c: Bool, ...) -> Bool` and branch on or apply `Bool.induct` to the concrete Boolean parameter |
| `else` branch binder is a negated function | `else { match h {} }` | `h` has type `when (cond) -> Empty`; apply positive evidence first: `match h(proof) {}` |
| Guard order affects `refl` reduction | Checking a symbolic `Int` comparison before a constant flag | Put constant/known-value guards *before* symbolic `Int` comparisons so `refl(false)` / `refl(true)` collapses |
| Per-call subprocess overhead (~0.5 ms/call) | Forking `spore` once per test case or inside a hot production loop | Emit a batch vector from one Spore invocation in L2 differential tests |
| Scope boundaries | Modeling JSON/YAML/Protobuf/HTTP/SQLite parsing or I/O glue in Spore | Model only the pure discrete decision kernel; keep parsing and I/O in the host language |
| Package cache path drift (project mode only) | Switching `SPORE_HOME` / `HOME` between `spore fetch --locked` and `spore check` | Keep `SPORE_HOME` and `HOME` consistent (defaults to `$HOME/.spore`; single-file zero-dependency specs avoid package caches entirely) |

## 4. CLI Discovery & Installation

[../scripts/spore_check.sh](../scripts/spore_check.sh) searches in this exact order:

1. `$SPORE_BIN` (if set and executable)
2. `spore` on `$PATH`
3. `$HOME/.local/bin/spore`
4. `${CARGO_HOME:-$HOME/.cargo}/bin/spore`

If none is found, it prints `CHECK spore UNAVAILABLE` and exits with code `2`. To install `spore`:

- **Prebuilt archive:** download the matching platform tarball from [Spore GitHub Releases](https://github.com/spore-lang/spore/releases) and place `spore` on `$PATH` or point `SPORE_BIN` at it.

- **From source (Rust):**

  ```bash
  cargo install --git https://github.com/spore-lang/spore --locked spore
  ```

  Add `--bin spore` to install only the `spore` binary, or run `cargo install --path crates/spore --locked` from a local checkout.
