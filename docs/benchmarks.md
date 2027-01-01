# Pull request benchmarks

[CE - Benchmark](../.github/workflows/ce-benchmark.yml) measures the test
merge for same-repository pull requests. A push to `main` records a baseline.
Two independent jobs contribute to one CodSpeed report.

## CPU simulation on GitHub-hosted Linux

The [three type checking benchmarks](../codspeed-simulation.yaml) measure
CPU work in memory. The [driver](../crates/sporec-typeck/examples/check_edits.rs)
parses 32 clients and a shared module, checks them, then applies and undoes
an edit eight times with the same `CheckSession`. Each edit affects one
expression, one callback choice, or the shared callback invocation.
Each simulated command covers one full session including the initial check.
[CPU Simulation](https://codspeed.io/docs/instruments/cpu) counts user-space
work, including process startup. System calls can appear in the trace but
do not contribute to the score. Use this score to compare CPU work across
revisions. It does not predict editor latency.

For a correctness check, run `cargo test --locked -p sporec-typeck --example check_edits`.
It compares edited and restored signatures and definition bodies with fresh
checks. The workflow runs this test outside the measured commands.

## Walltime on Manifold macOS

The [five elapsed-time benchmarks](../codspeed.yaml) run on an isolated
Apple Silicon VM. Only this job waits for the exclusive Mac slot.

- **CLI** starts a release process for each sample. It checks a small algebra
  example and the version comparison module with `SPORE_CACHE=off`. The
  operating system may already have the source files in memory.
- **Native execution** starts a prebuilt program for each sample. The
  [segment loop](../tools/benchmarks/segments.sp) advances a polyline 40,000
  times, passing records between functions. The [packet loop](../tools/benchmarks/snapshots.sp)
  holds a 4 KiB snapshot across each of 12,000 writes and reads the old header.
  A pinned [Mathlib consumer](https://github.com/spore-lang/mathlib/tree/2390de4a439e86637ae7ab2ca7e4d532fa654814/tests/consumer)
  runs its own application checks and exits with a failure on a wrong answer.
  The workflow builds and verifies all three programs before measurement.

## Comparing results

Check both revisions and compare each benchmark using the same instrument.
The first simulation on `main` establishes a new type checking baseline.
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
