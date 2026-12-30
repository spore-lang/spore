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

During `v0`, pin the `spore-lang/spore-spec` checkout's `ref` to a fixed tag
such as `refs/tags/v0.1`. Upgrade it explicitly, not via the moving `v0` tag.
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

Use a trusted local `spore-spec` checkout with `Cartesian.ExpressionAudit`
and the `dependent-implicit-*` cases. This opt-in task is independent of
the pinned conformance catalog. It compiles the generated `ObservedCalls`
module with Agda in safe mode, then removes its temporary directory.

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
every pair of types in both directions with `Checker::equal` and does the
same for the terms when the types agree. A negative comparison between
siblings is possible in a well-typed program. In particular two local
proofs of the same `Id` need not be convertible.

`ExpressionAudit` checks one table of positions, classifiers and normal
forms. Its `Between` theorem gives the typed conversion criterion for any
two ordinary positions. `Inference.Conversion` uses the declaration's
instruction and argument stack, independently of the reported result.
`Inference.Comparison` also computes a sufficient depth for each tree.
The harness checks that the catalog examples fit the current depth.

A separate probe compares two lists of length 48 that differ only in the
last item, `keep(x)` versus `x`. The checker runs out of comparison depth
there. The probe also compares the second list with a call returning the
first. For each cutoff, Agda checks the negative answer at depth 48 and
recovers a conversion at depth 49. This characterizes an implementation
limit without adding a language rule or changing the checker.

The fragment covers uniquely resolved pure first-order calls, small type
parameters, `List` values, `Id` indices and witnesses, and one source guard
with potentially many clauses on a path projection. Open definitions may
use other such definitions acyclically and must reduce to a projection or
an empty list. The parser, the two projections, general recursive
definitions, the separate head reduction step limit and the full Rust
conversion algorithm remain outside the proof.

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
