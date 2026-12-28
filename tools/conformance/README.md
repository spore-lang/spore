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

## Replay dependent calls

Use a trusted local `spore-spec` checkout that includes
`Cartesian.CallReplay`, `Cartesian.CallContext` and the `dependent-implicit-*` cases.
This opt-in check is independent of the pinned conformance catalog.

```bash
SPORE_SPEC="$(cd ../spore-spec && pwd)" mise run replay:calls
```

The [replay example](../../crates/sporec-typeck/examples/replay_calls/main.rs)
parses each selected file once. It produces two independent inputs to Agda.

- [Source projection](../../crates/sporec-typeck/examples/replay_calls/source.rs)
  reads the declared binders, return expression, caller context, placeholders,
  operands, expected type and face from the unelaborated AST. Agda derives an
  open kernel interpretation for each distinct signature and body by
  walking the binders in order. `Cartesian.CallDefinitions` checks types,
  values of earlier types and witnesses of `Id[A, x, y]` for two earlier
  values of the same type. Either endpoint can be implicit or explicit.
  A body can return an empty list, a bound value or a bound witness.
  Adding such a declaration needs no per-function Agda instance.
- [Core readback](../../crates/sporec-typeck/examples/replay_calls/readback.rs)
  runs on the image returned by `check_package`. It uses fresh local keys and
  reads the selected global, `Instantiate`, `Call` and each `Cube` wall. It
  substitutes the actual arguments into the checked signature in binder order
  and asks `Image::whnf` to reduce the call. For a rejection the diagnostic
  must be an inference or type error inside the selected expression.

Agda checks each caller annotation against the preceding binders, even for
a rejected query. It recomputes the implicit values and the domains of
later arguments from the source projection. A successful comparison also
checks the caller context, result, reduced constructor or local, and the
ordered list of walls. Assignments within a conjunction use binder order.
The generated module extracts a typing derivation for each successful
observation and a refutation for each rejected query, within this fragment.
For each successful query, the derivation is also used to construct an open
kernel term and a proof of its reduction. `Trace.aligned` equates the full
sequence of calls derived from the source with the sequence in the image.
`Cartesian.CallContext.Elaborated.exact` proves that each kernel reduction
agrees with its entry in this sequence, including each live wall. For
example, `unpack(r, q)` recovers `[Int, Bool, x, y]` from two witnesses in
reverse order. The type of `w` alone determines both placeholders in
`choose[_, _, w]()`. In `across(x, y, q, r)` the result is `q`, whose type mentions
`x` across the intervening binder `y`. Even when `v` and `w` have exactly
the same type, `forward(y, w)` must return `w`.

With `q : Id[Int, x, y]`, the result of `finish(q)` reduces to `y`. A
`refl(x)` check against `finish(q) ~= x` still fails. Supplying `q` to
`carry[_, _, _, q]()` recovers `[Int, x, y, q]` and returns `q`.
For `relay(q, r)`, the end of the first witness and the start of the
second must infer the same middle argument. Only fixed constructors and
numeric indices encode the source and image.

The replay covers the listed pure calls at the small universe, a path with
one source guard, and `refl(z)` against `f(args) ~= z`. It assumes a uniquely
resolved head and independently synthesizable operands. Unsupported selected
syntax or core stops the run. The comparison checks these observations.
The parser, the two projections, general conversion and the full checker
remain outside the proof.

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
