# Pull request benchmarks

[CE - Benchmark](../.github/workflows/ce-benchmark.yml) measures the test
merge for same-repository pull requests. A push to `main` records a baseline.
Two independent jobs contribute to one CodSpeed report.

## CPU simulation on GitHub-hosted Linux

The [five simulated benchmarks](../codspeed-simulation.yaml) compare
user-space CPU work across revisions, including process startup.
[CPU Simulation](https://codspeed.io/docs/instruments/cpu) excludes system
calls from the score even when they appear in the trace. These scores do
not predict editor latency or elapsed time on Apple Silicon.

The [type checking driver](../crates/sporec-typeck/examples/check_edits.rs)
parses 32 clients and a shared module, checks them, then applies and undoes
an edit eight times with the same `CheckSession`. Each edit affects one
expression, one callback choice, or the shared callback invocation.
Each of the three commands covers a full session including the initial check.

For a correctness check, run `cargo test --locked -p sporec-typeck --example check_edits`.
It compares edited and restored signatures and definition bodies with fresh
checks. The workflow runs this test outside the measured commands.

The workflow builds two native programs with the release CLI and checks
their answers before measuring the executables. The [segment loop](../tools/benchmarks/segments.sp)
advances a polyline 40,000 times, passing records between functions.
The [buffer loop](../tools/benchmarks/snapshots.sp) holds a 4 KiB snapshot
across each of 12,000 writes and reads the old header.

## Walltime on Manifold macOS

The [three elapsed-time benchmarks](../codspeed.yaml) run on an isolated
Apple Silicon VM. Only this job waits for the exclusive Mac slot.

- **CLI** starts a release process for each sample. It checks a small algebra
  example and the version comparison module with `SPORE_CACHE=off`. The
  operating system may already have the source files in memory.
- **Mathlib** runs a pinned [consumer](https://github.com/spore-lang/mathlib/tree/2390de4a439e86637ae7ab2ca7e4d532fa654814/tests/consumer)
  with a 15-second sampling budget. The workflow builds and verifies it
  before measurement. The program also checks its answers on every run.

## Comparing results

Pull requests that only add or edit the top-level READMEs or Markdown guides
directly under `docs/` skip both benchmark jobs. They do not reserve a Mac VM.
Pushes to `main` and manual baseline runs keep both measurements.

Check both revisions and compare each benchmark using the same instrument.
The first simulation on `main` establishes a baseline for all five CPU benchmarks.
CodSpeed may display the previous macOS results as skipped benchmarks.
Those values come from the base run and are not fresh samples.
For a stack, compare each layer with its immediate base and the final layer
with `main`. If the base is missing, report the measurements separately.
Use the manual dispatch on `main` to refresh a missing baseline.
Use local measurements for focused experiments, coordinating one at a time
on shared hardware. Use the CodSpeed comparison for PR performance claims.

## Runner setup

Enable CodSpeed for `spore-lang/spore`. Linux simulation runs independently
of `MANIFOLD_MACOS_BENCHMARKS`. For walltime, configure Manifold for the exact
workflow path and `Spore benchmark` job. Allow `push` and `workflow_dispatch`
on `main` and trusted, same-repository `pull_request` runs targeting `main`
directly or through a GitHub stack rooted at `main`. Check the stack in
Manifold before assigning a runner.
Reject forks and require approval for untrusted actors in Manifold. Keep
the VM disposable, isolated from host credentials and reserved for one
job. Include both `manifold-macos-arm64-full` and the run-specific label.

After checking the webhook, job policy, VM and Rust toolchain, set the
GitHub Actions repository variable `MANIFOLD_MACOS_BENCHMARKS` to `true`.
Until then the job stays skipped. Confirm a recorded baseline and a PR
report before treating the integration as active.
