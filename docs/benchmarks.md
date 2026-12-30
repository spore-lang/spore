# Pull request benchmarks

Once enabled, [CE - Benchmark](../.github/workflows/ce-benchmark.yml) runs the
[CodSpeed suite](../codspeed.yaml) in walltime mode on one isolated
Apple Silicon VM at a time. A push to `main` records a baseline. For a
same-repository pull request into `main`, CodSpeed compares the test merge
with the latest measured base commit. Check the two revisions in the report
before quoting a result. Use the manual dispatch on `main` to refresh a
missing baseline.

- **CLI** starts a release process for each sample. It checks a small algebra
  example and the version comparison module with `SPORE_CACHE=off`. The
  operating system may already have the source files in memory.
- **Type checking** starts one process per session. The
  [driver](../crates/sporec-typeck/examples/check_edits.rs) parses 32 clients
  and a shared module, checks them, then applies and undoes an edit eight
  times with the same `CheckSession`. Each edit affects one expression, one
  callback choice, or the shared callback invocation. The measurement covers
  the whole session, including startup and the first check.

For a correctness check, run `cargo test --locked -p sporec-typeck --example check_edits`.
It compares edited and restored signatures and definition bodies with fresh
checks. Build time and this test are outside the measured commands. Use local
measurements for focused experiments, coordinating one at a time on shared
hardware. Use the CodSpeed comparison for PR performance claims.

## Runner setup

Enable CodSpeed for `spore-lang/spore`. Configure Manifold for the exact
workflow path and `Spore benchmark` job. Allow `push` and `workflow_dispatch`
on `main` and trusted, same-repository `pull_request` runs targeting `main`.
Reject forks and require approval for untrusted actors in Manifold. Keep
the VM disposable, isolated from host credentials and reserved for one
job. Include both `manifold-macos-arm64-full` and the run-specific label.

After checking the webhook, job policy, VM and Rust toolchain, set the
GitHub Actions repository variable `MANIFOLD_MACOS_BENCHMARKS` to `true`.
Until then the job stays skipped. Confirm a recorded baseline and a PR
report before treating the integration as active.
