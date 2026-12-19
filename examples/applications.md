# Run a release check in Spore

From the repository root, build the interpreter and two example hosts.
Sprout requires Unix. The hosts load their Spore sources from this checkout
at startup. The console CLI alone has neither raw input nor process grants.

```sh
cargo build --release --locked -p spore --bin spore \
  -p sporec-driver --example utf8check -p spore-batch --example sprout
bin="$PWD/target/release"
"$bin/examples/sprout" 10 \
  "$bin/spore" run examples/semver/spore.toml -- validate 1.0.0-rc.1 ::: \
  "$bin/examples/utf8check" README.md examples/exprc.sp ::: \
  "$bin/spore" run examples/exprc.sp
```

This runs three checks concurrently with one ten-second timeout. Replace
`1.0.0-rc.1` with `1.0.0-rc.01`: the batch should fail but still report the
other two results. The programs below also run independently.

## SemVer

```sh
"$bin/spore" run examples/semver/spore.toml -- validate 1.2.3+build.007
"$bin/spore" run examples/semver/spore.toml -- compare 1.0.0-rc.2 1.0.0-rc.10
```

The [CLI](semver/src/main.sp) prints `valid` and `less` respectively. A valid
comparison prints `less`, `equal` or `greater` and exits 0. Invalid input
prints `invalid` and exits 1; incorrect usage exits 2. Pass bare
[SemVer 2.0.0](https://semver.org/spec/v2.0.0.html) versions, not `v` tags
or ranges. No whitespace is stripped.

[Version](semver/src/precedence.sp) carries erased evidence that its core,
pre-release and build identifiers pass `canonical`. Decimal comparison uses
length and digit order, not a bounded integer conversion. Rendering retains
metadata; precedence ignores it. The witness enforces this validator, not a
proof that the validator implements the entire standard. The [CLI tests](../crates/spore/tests/semver.rs)
check every ordered pair in a precedence chain, long numbers and bad inputs.

## UTF-8 check

```sh
"$bin/examples/utf8check" README.md examples/semver/src/main.sp
printf 'ok\355\240\200' | "$bin/examples/utf8check"
```

The first invocation is silent on success. The second reports byte `2`, the
zero-based start of a surrogate sequence, and exits 1. An incomplete sequence
at EOF also reports its start. The [host](../crates/sporec-driver/examples/utf8check.rs)
reads files or stdin (`-` or no paths), returns up to 4096 raw bytes per read
and exits 2 on I/O or application errors. The application cannot open paths.

The [decoder](utf8check/src/main.sp) carries the restricted range for the
next continuation byte across reads. `chunks` proves for any pure transition
and initial state that scanning `append(x, y)` equals scanning `x` then `y`.
EOF is applied only once. This says nothing about the numerical ranges:
Rust's `from_utf8` checks validity and the first error at every split of a
boundary corpus. This interpreted byte loop favors inspectability over speed.

## Sprout

```sh
"$bin/examples/sprout" 5 /bin/echo first ::: /bin/echo second
"$bin/examples/sprout" 1 /bin/sleep 30
```

Pass a timeout in whole seconds (1–86400), then one to eight commands with
absolute executable paths. A separate `:::` argument starts the next command.
The [launcher](../crates/spore-batch/examples/sprout.rs) grants each exact
argument vector once with empty stdin and environment, in the current
directory. Arguments are UTF-8 and no shell is inserted. This is not a sandbox:
only run trusted commands. Output is forwarded as raw bytes.

The [Spore plan](sprout/src/main.sp) races `Task.all` against `/bin/sleep`.
If the batch wins, Sprout publishes captures and numbered statuses in input
order and exits 0 if all succeeded or 1 on any failure, including incomplete
capture. Each pipe retains at most 64 KiB. If the timer wins, Sprout cancels
unfinished requests, publishes no partial results and exits 124. Usage,
timer or host errors exit 2.
The timer starts as a child process, not at CLI startup. This is not a hard
wall-clock bound. Cancellation waits for the [batch host](batch/README.md)
to stop and reap direct children; it does not kill arbitrary descendants.
The host checks for outstanding jobs before close. These are runtime checks,
not proofs of OS scheduling or cleanup.

## Exprc

```sh
"$bin/spore" run examples/exprc.sp
```

The [direct evaluator and stack VM](exprc.sp) compute `1 - (6 * 7)` as
`-41` and a one-element stack containing `-41`. The sample is not the proof.
For every expression `e`, continuation `k` and stack `s`, `correct` proves
`execute(compile(e, k), s) ~= execute(k, push(eval(e), s))` by structural
induction. With `Halt` and an empty stack this gives the example's comparison.
The two semantics share arithmetic. This does not verify the Rust interpreter.

## Reproduce the evidence

```sh
cargo test --workspace --locked
# Both comparisons use this checkout's release binaries built above.
python3 examples/utf8check/differential.py
# Optional: make node-semver 7 available to Node's require('semver').
node examples/semver/differential.cjs
```

The [proof tests](../crates/sporec-driver/tests/language/examples.rs) check
originals, equivalent rewrites and deliberate faults. Reuse a witness for a
different core, reverse a chunk or swap VM operands: each is rejected before
execution. A wrong UTF-8 range can still type-check. Try widening the first
continuation after `ED` from 159 to 160 and run the Rust differential test.
The Python check also exercises the file host. The Node comparison excludes
prefix normalization and numbers beyond the reference library's limits.

For a local throughput measurement, time the release binary, not `cargo`:

```sh
time "$bin/examples/utf8check" < /dev/null
dd if=/dev/zero bs=65536 count=1 2>/dev/null | time "$bin/examples/utf8check"
```

Compare several runs on the same machine. Both include source checking,
linking and startup; the second also scans 64 KiB of valid ASCII.
