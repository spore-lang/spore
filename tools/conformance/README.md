# Rust Conformance and Agda Replay Runners

This directory holds the Rust compiler's black-box conformance runner and Agda
observation replay harness against a local checkout of
[`spore-lang/spore-spec`](https://github.com/spore-lang/spore-spec).

## Build observer binaries

```bash
cargo build --locked -p sporec-driver \
  --example observe \
  --example platform_events \
  --example platform_resources
```

## Run the conformance suite

Execute [`rust_observer.py`](rust_observer.py) inside the `spore-spec` Python
environment so it loads `spore_spec`'s verdict engine directly without copying
spec code into this repository:

```bash
uv run --project ../spore-spec python tools/conformance/rust_observer.py \
  --spec ../spore-spec/spec \
  --observer target/debug/examples/observe \
  --revision "$(git rev-parse --short HEAD)" \
  --output .artifacts/conformance/observations.json
```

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

Pass `--all-scalars` to also compare all 1,112,064 Unicode scalars encoded by
`os.Path.from_text` against Python UTF-8.

## Unit tests

```bash
python3 -m unittest discover -s tools/conformance
```
