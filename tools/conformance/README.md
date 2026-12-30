# Rust Conformance and Agda Replay Runners

This directory holds the Rust compiler's black-box conformance runner and Agda
observation replay harness against a local checkout of
[`spore-lang/spore-spec`](https://github.com/spore-lang/spore-spec).

[Conformance CI](../../.github/workflows/ci-conformance.yml) runs the complete
catalog with `observe` on pull requests, merge groups and pushes to `main`.
Each push to `main` also runs `observe_native` (built with `--release`) against
the same specification. Use `workflow_dispatch` to run either or both observers
on demand.

An empty catalog or any failed or uncovered claim fails the job. Download
the `conformance-<observer>` artifact for individual observations. These jobs
are separate from workspace tests and the selected Agda replays below.

During `v0`, pin the `spore-lang/spore-spec` checkout to a fixed release tag
or an exact commit while implementing changes ahead of a release. CI uses
[`80d1c7d`](https://github.com/spore-lang/spore-spec/commit/80d1c7dd767590e3a64455ea576c0b8be919c923)
for the numeric and scalar contracts and the expanded type of `Rat.NonZero`.
The earlier `v0.1` catalog predates these contracts. Upgrade the pin explicitly.
Starting with `v1`, track the selected major tag (for example, `refs/tags/v1`)
to pick up compatible correctness fixes automatically. Switching majors
requires an explicit change. To reproduce a run, use the commit in the
checkout log for both the catalog and its Python package.

## Build observer binaries

```bash
cargo build --locked -p sporec-driver \
  --example observe \
  --example platform_events \
  --example platform_resources
```

## Run the conformance suite

Execute [`rust_observer.py`](rust_observer.py) inside the `spore-spec` Python
environment from the same checkout as `--spec`. The compiler receives the
sources and requested names, not the expected results. `spore_spec` judges the
replies. Choose an `--output` path inside the current working directory:

```bash
uv run --frozen --project ../spore-spec python tools/conformance/rust_observer.py \
  --spec ../spore-spec/spec \
  --observer target/debug/examples/observe \
  --revision "$(git rev-parse --short HEAD)" \
  --output .artifacts/conformance/observations.json
```

## Observe managed native programs

Build the native observer with the compiler's embedded runtime:

```bash
cargo build --release --locked -p sporec-driver --example observe_native
uv run --frozen --project ../spore-spec python tools/conformance/rust_observer.py \
  --spec ../spore-spec/spec \
  --observer target/release/examples/observe_native \
  --revision "$(git rev-parse --short HEAD)-managed" \
  --output .artifacts/conformance/native.json
```

Both observers use the same parser, checker and request format. For each
**dynamic** binding, `observe_native` uses the same Cranelift backend as
`spore build` and runs the resulting executable in a fresh process with an
empty environment. A build or runtime error is reported for that binding. The
observer neither reads expected values nor falls back to the evaluator.

Use `--observer target/debug/examples/observe_native` in the replay command
below to check compiled observations with Agda. The optional Platform and
batch examples are separate Rust executables, not compiled by the observer.
A passing run checks these finite observations, not all possible programs.

## Compare the bootstrap interpreter

The [bootstrap instructions](../../bootstrap/README.md) run the same request
through `native`, `interp-rust` and `interp-spore`. To measure partial coverage,
pass `--observer target/debug/examples/observe_spore` to the conformance runner.
Unlike `observe_native`, this host-only observer links the interpreter at build
time and passes each checked binding to it as data in a fresh runtime.
For a binding listed in `unsupported`, the observation is `unknown` and the
verdict is `uncovered`, not a pass. The full runner exits nonzero on incomplete
coverage. Syntax and static results still come from the shared Rust frontend.

## Run Agda observation replay

With Agda 2.9.0 on `PATH` and a local `spore-spec` checkout containing `spec/`
and `proofs/`:

```bash
python3 tools/conformance/replay_rust.py \
  --spec-repo ../spore-spec \
  --observer target/debug/examples/observe \
  --platform-events target/debug/examples/platform_events \
  --platform-resources target/debug/examples/platform_resources
```

With no path options the runner looks for `../spore-spec/{proofs,spec}`.
`--spec DIR` uses the `proofs/` next to that directory unless `--proofs DIR`
is also specified. With `--proofs` alone the runner skips the race, process
and stream fixtures. Pass `--batch-report FILE` for
the optional Unix report example, or `--all-scalars` to compare all 1,112,064
Unicode scalars encoded by `os.Path.from_text` against Python UTF-8.

## Replay dependent expression trees

Use a trusted local `spore-spec` checkout with `Cartesian.ExpressionAudit`,
`Cartesian.RecursiveKernel` and the corresponding conformance cases. This
opt-in task is independent of the pinned catalog. It compiles the generated
`ObservedCalls` module with Agda in safe mode, then removes its temporary
directory.

```bash
SPORE_SPEC="$(cd ../spore-spec && pwd)" mise run replay:calls
```

Add `--keep` to retain the verified module and its proof dependencies
under the printed `.artifacts/calls.*` directory. In `ObservedCalls.agda`
each query names its source inputs. For example, `Side.Kernel side45`
takes the caller frame and `evidence45` for the original wall. The
analogous entry point for a reflexivity check is
`Compare.Kernel caller37 lhs37 rhs37 witness37`. These ordinals refer
to the current catalog order. The names let clients instantiate just the
theorem they need without pasting the source tree into a second proof.

The [test harness](../../crates/sporec-typeck/src/replay_calls/mod.rs)
parses each file once and produces two inputs. It runs in the unit test
build so it can keep the `Checker` returned by `World::package` followed by
`elaborate`, the same path used by `check_package`. The public compiler API
is unchanged.

- [Source projection](../../crates/sporec-typeck/src/replay_calls/source.rs)
  visits the selected queries and their reachable definitions before
  elaboration. It preserves caller annotations, parameter order, application
  trees, placeholders and source guards. Agda checks the caller prefix and
  open bodies, solves the implicit arguments at each application, and uses
  the earlier arguments in later domains and the result.
- [Core readback](../../crates/sporec-typeck/src/replay_calls/readback.rs)
  uses fresh binder keys in the checked image. It records unreduced terms
  including inserted arguments, specialized types, live cube walls and
  results obtained with `Checker::reduce`. It also reads each open definition
  at its original module position. Distinct definitions may implement the
  same projection. Agda checks their bodies and the identity of the callee
  at every occurrence, including calls inside other definitions.
- For an accepted query Agda compares the complete observation by
  reflexivity. For a rejection it refutes the projected typing derivation.
  Rust requires a type or inference error within the selected expression.
  Unsupported syntax or core fails the run. Diagnostic text, source
  spelling and pretty-printed terms do not enter the proof.

For example, given `q : Id[Int, x, y]`, `finish(hold(keep(x), keep(y), q))`
gets the hidden endpoints `keep(x)` and `keep(y)` from the type of `hold`.
Inserting `x` and `y` directly would preserve the normal form but change the
observed tree. The same check applies to arguments discarded by a projection,
to parameter and result types, and to each live clause of a wall. With
`refl(z)` against `x ~= y` all three expressions matter.

### Conversion in the caller scope

Readback visits complete subexpressions in postorder, preserving distinct
occurrences even if the compiler shares a term. In each scope it compares
every pair of types in both directions with `Checker::compare` and does the
same for the terms when the types agree. Only `Equal` makes `Checker::equal`
succeed. Readback also distinguishes a mismatch from a stopped search and
fails the replay on exhaustion. A mismatch between siblings can be valid.
Two local proofs of the same `Id`, for instance, can have distinct values.

`ExpressionAudit` checks the table of positions, classifiers and normal
forms. `Between.verified` recovers a typed conversion from the structural
comparison. For example, the lists at positions 196 and 390 in `audit124`
differ only in the spelling of the last element, `keep(y)` versus `y`.
One unit per operand suffices for the structural check at length 64. The
earlier depth check fails at 48 and succeeds at 65. The numbers describe
the implementations and impose no length limit on the language.

The [conversion guard](../../crates/sporec-typeck/src/normalize.rs) spends
no allowance on unchanged constructor fields. Each operand has its own
counter. On its last unit, an operand can still descend into actual children
of an exposed head no taller than its input. This makes progress even when
both sides rebuild a list recursively. Eta and renaming can produce new
terms and always consume available allowance. Syntactic identity still
succeeds at zero. The independent head reduction and alias limits remain.

The compiler also tests a long list passed through a local alias. One
simultaneous substitution can turn `x` into `y` and a second one can turn
`y` into `Int`. The checker reuses only subtrees the current substitution
left in place. Shadowing a key starts a separate substitution. The height
table is independent and borrowed only while the measured roots are live.
The Rust tests cover sharing, stack growth and release of field origins.
The Agda replay checks the observed terms and conversion steps.

### Recursion on a known list

The [recursive readback](../../crates/sporec-typeck/src/replay_calls/readback/recursive.rs)
recognizes two pure clauses over `List[Int]`, returning `[]` or rebuilding
an item with a recursive call on the original tail. It checks binder
positions against the parsed caller, checks the three comparisons needed
by `refl`, and records the actual inputs, weak heads and both counters
inside `Checker::conv` for the forward comparison. Each new pair must be
the residual call and literal tail from the preceding step. This recorder
exists only in the test build. The harness reruns the checker's flow analysis
on the same image to extract the unary self-edge. For a rejected caller it
requires a type error in the witness and checks the declaration separately.

Agda checks this edge, both endpoints, the witness, the reduced elements,
the before and after heights and the counter sequence down to the empty
clause. The left counter stops decreasing at one and the right stays at its
initial value. `CopyKernel.proof` interprets the witness after arbitrary
kernel substitution. `CopyKernel.commutes` compares substitution before
and after list induction. Both use the same positions as `Copy.verify`.

The general theorem needs specified equations and termination for calls
reachable from the two operands. The source replay covers uniquely resolved
pure first-order calls, small type parameters, lists, `Id` indices and
witnesses, and one source guard with potentially many clauses on a path
projection. Acyclic definitions export projections or empty lists. The
recursive case above has its own checked equations. The parser, projections
and arbitrary Rust executions, including opacity, general recursion and
the independent head reduction limit, remain outside this correspondence.

## Standard library examples

`stdlib/examples.json` is the offline copy of the referenced spec cases.
Refresh it from a trusted checkout with
`spore doc --stdlib stdlib --spec-repo ../spore-spec -f examples`.
Review the diff and translation status before replacing the bundle.

Examples for library APIs outside the core contract, such as `os.Path`,
belong in `stdlib/local-examples.toml`. They are available offline and
with `--spec-repo`, but never receive spec verification credits. Set
`file = "stdlib/local-examples.toml"` and `rules = []`; IDs must not
overlap with spec cases.

## Unit tests

```bash
uv run --project ../spore-spec python -m unittest discover -s tools/conformance
```

Without `spore_spec`, `python3 -m unittest discover -s tools/conformance` runs
the standalone tests and skips the verdict integration tests.
