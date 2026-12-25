# Batch Differential Testing (L2)

Load this reference when comparing a verified pure Spore contract against a host-language implementation (Python, Rust, Go, TypeScript, C++) across large discrete input grids.

## Why Pair L1 Proofs with L2 Differential Testing

- **L1 (compile-time proofs + `spore test`)** guarantees internal consistency of the specification: universal rejection laws, boundary guards, state invariants, and totality.
- **L2 (batch differential comparison)** checks that the *host implementation* actually matches that specification across thousands of cases — catching routing/import mistakes, bypassed validators, off-by-one or divide-by-zero crashes, and missing fields in snapshot/resume guards.

## Avoiding Subprocess Overhead: The Batch-Output Rule

Do **not** fork `spore run` or a compiled Spore binary once per test case (~0.5 ms/call overhead turns 10,000 cases into 5+ seconds of process creation). Instead, emit the entire result vector in **one** invocation and parse it once in the host harness.

### Pattern A: Zero-Dependency Standalone `.sp` (Recommended Default)

No `spore.toml` and no external packages are needed. Return a `List[Int]` (or encoded integers/tuples) from `fn main()`, run once with `spore run` (or build once with `spore build`), and cross-check native codegen against the reference interpreter with `--interpret`.

```spore
fn validate_span(start: Int, end: Int, max_len: Int) -> Bool {
    if start >= 0, start < end, end - start <= max_len { true } else { false }
}

fn bit(ok: Bool) -> Int {
    if ok { 1 } else { 0 }
}

fn main() -> List[Int] {
    [
        bit(validate_span(0, 10, 10)),
        bit(validate_span(0, 11, 10)),
        bit(validate_span(5, 5, 10)),
        bit(validate_span(-1, 5, 10))
    ]
}
```

Both `spore run` and `spore run --interpret` print the exact constructor tree to stdout:

```text
List[Int].Item { value: 1, rest: List[Int].Item { value: 0, rest: List[Int].Item { value: 0, rest: List[Int].Item { value: 0, rest: List[Int].Empty {} } } } }
```

In a host harness (for example Python), run the Spore oracle once, extract every `value: <int>` in order, and compare against the host function:

```python
import re
import subprocess

out = subprocess.check_output(
    ["spore", "run", "/tmp/spore-verify/span/oracle.sp"],
    text=True,
)
expected = [int(v) for v in re.findall(r"value:\s*(-?\d+)", out)]

cases = [(0, 10, 10), (0, 11, 10), (5, 5, 10), (-1, 5, 10)]
assert len(expected) == len(cases)
for idx, (args, exp) in enumerate(zip(cases, expected)):
    got = int(host_validate_span(*args))
    assert got == exp, f"mismatch #{idx} args={args}: host={got} spore={exp}"
```

For large grids (1k-20k cases), generate the Spore list inside a pure recursive function using the exact same deterministic case generator (or fixed-seed LCG) as the host script, or pack multiple Boolean flags into one `Int` bitmask per case so output stays compact. Verify the oracle matches `--interpret` once via `scripts/spore_check.sh --interpret`.

### Pattern B: Project Mode with `basic-cli` (Streaming / Large Grids)

When test inputs are too large to embed directly in source or require streaming stdin/stdout records, create a temporary project in the sandbox (`<git-dir>/spore-verify/<topic>/`) using `basic-cli`, read or iterate the input batch in one run, and emit one compact result line per case for the host harness to diff.

## Designing High-Signal Input Grids

Combine three layers so bugs surface with minimal case counts:

1. **Exhaustive Cartesian product** over small discrete dimensions (all Boolean flags, enum variants, and state pairs).
2. **Boundary values** for every numeric/interval parameter (`-1`, `0`, `1`, `limit - 1`, `limit`, `limit + 1`, empty/singleton/duplicate states).
3. **Fixed-seed sweep** (1k-20k deterministic pseudo-random tuples) for multi-parameter integer interactions.

## Mismatch Triage & Regression Loop

1. Isolate the **first minimal counterexample** (shrink dimensions until removing any condition passes).
2. Determine the root cause:
   - **Host implementation bug:** add a minimal parameterized regression unit test in the host repository capturing the exact failing input, fix the host code, and rerun L2 to `0 mismatches`.
   - **Specification misunderstanding:** update the `.sp` contract first from the authoritative requirement, rerun L1 (`scripts/spore_check.sh`) to confirm proofs and tests pass, then rerun L2.
3. Keep temporary specs and harness scripts inside `<git-dir>/spore-verify/<topic>/` or `/tmp/spore-verify/<topic>/`. Remove scratch outputs or keep them out of git unless the user explicitly asks to maintain a checked-in verified core.
