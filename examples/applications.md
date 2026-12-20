# Run a release check in Spore

Start with `spore` and Git on a Unix development machine. No application
requires Rust source or a custom launcher. To build the toolchain itself
from this checkout, use `cargo build --release --locked -p spore` and
`export PATH="$PWD/target/release:$PATH"`.

From the repository root:

```sh
for app in examples/semver examples/utf8check examples/sprout; do
  spore fetch "$app"
  spore check "$app"
  spore test "$app"
done
spore check examples/exprc.sp
spore test examples/exprc.sp
spore build examples/semver
spore build examples/exprc.sp
spore build --allow-argv-read examples/utf8check
spore build --allow-argv-exec '1,:::' examples/sprout

bin="$PWD/target"
"$bin/sprout" 10 \
  "$bin/semver" validate 1.0.0-rc.1 ::: \
  "$bin/utf8check" README.md examples/exprc.sp ::: \
  "$bin/exprc"
```

This runs three checks concurrently with a shared ten-second deadline.
Change `1.0.0-rc.1` to `1.0.0-rc.01`: the batch exits 1 but still reports
the other two results. Copy the four executables to a different directory
on a compatible machine, set `bin` to that directory and substitute local
input paths. The executables need neither the checkout, the Git cache nor a
`spore` installation. These default builds embed checked core and the
interpreter. The same checks also work with native binaries.

The three command-line applications pin the same [basic-cli commit](https://github.com/spore-lang/basic-cli/tree/b3339f6b8f1ae3e34bbdc586b3cb4b0be4b091f1).
Only the first fetch needs the network. Application logic is in Spore.
The [Unix provider](../crates/spore-batch/src/cli.rs) implements stream I/O,
handles, timers and process grants. [Permissions](platform/README.md#run-a-unix-basic-cli-application)
are off by default. Supply the same flags to `spore run` for development:

```sh
spore run --allow-argv-read examples/utf8check -- README.md
spore run --allow-argv-exec '1,:::' examples/sprout -- 5 /bin/echo hello
```

## Build machine code

Use the same Rust 1.95 toolchain for both checkouts and application builds.
Build a trusted [compiler revision](https://github.com/spore-lang/spore/commit/49d8e80964000f3316a2bd337269bed0b091b3f4)
separately. In that checkout run
`cargo build --release --locked -p sporec-driver -p spore-rt` and
`export SDK="$PWD/target/release"`. Keep `sporec`, `libspore_rt.rlib` and
`deps/` together. Return to the application checkout after `spore fetch`:

```sh
cargo build --release --locked -p spore -p spore-batch
export PATH="$PWD/target/release:$PATH"
bin="$PWD/target/native"
spore build --native "$SDK" examples/exprc.sp -o "$bin/exprc"
spore build --native "$SDK" examples/semver -o "$bin/semver"
spore build --native "$SDK" --allow-argv-read examples/utf8check -o "$bin/utf8check"
spore build --native "$SDK" --allow-argv-exec '1,:::' examples/sprout -o "$bin/sprout"
"$bin/sprout" 10 "$bin/semver" validate 1.0.0 ::: "$bin/utf8check" README.md ::: "$bin/exprc"
SPORE_TEST_NATIVE_SDK="$SDK" cargo test --release --locked -p spore --test applications --test semver
```

Use fresh output paths. `spore` checks the package origin and ABI, then
passes the same resolved sources and import maps to `sporec` for checking
and native compilation. The grants are supplied separately. The build links
the Unix provider from `libspore_batch.rlib` beside `spore`; a CLI-only wheel
is not an SDK. The resulting executable needs neither compiler nor interpreter.
Both modes use the same per-invocation policy. Unsupported code, a missing
SDK or an incompatible provider fails the build instead of changing modes.

## SemVer

```sh
"$bin/semver" validate 1.2.3+build.007
"$bin/semver" compare 1.0.0-rc.2 1.0.0-rc.10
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
"$bin/utf8check" README.md examples/semver/src/main.sp
printf 'ok\355\240\200' | "$bin/utf8check"
```

The first invocation is silent on success. The second reports byte `2`, the
zero-based start of a surrogate sequence, and exits 1. An incomplete sequence
at EOF also reports its start. The [application](utf8check/src/main.sp)
opens each supplied path or stdin (`-` or no paths), closes each handle and
reports the first error per file. I/O and permission errors exit 2. Like all
basic-cli commands, paths passed through argv must be UTF-8; contents need not be.

The [decoder](utf8check/src/decoder.sp) carries the restricted range for the
next continuation byte across reads. `chunks` proves for any pure transition
and initial state that scanning `append(x, y)` equals scanning `x` then `y`.
EOF is applied only once. This says nothing about the numerical ranges:
[process tests](../crates/spore/tests/applications.rs) compare validity and
first error against Rust at every split of a boundary corpus, with the split
placed at the actual 4096-byte read boundary.

## Sprout

```sh
"$bin/sprout" 5 /bin/echo first ::: /bin/echo second
"$bin/sprout" 1 /bin/sleep 30
```

Pass a timeout in whole seconds (1–86400), then one to eight commands with
absolute executable paths. A separate `:::` argument starts the next command.
The launcher policy skips the deadline argument and grants each exact vector
once with empty stdin and environment, in the current directory. No shell is
inserted. This is not a sandbox: only run trusted commands.

The [Spore application](sprout/src/main.sp) parses and validates the whole
batch before racing `Task.all` against `clock.after`. If the batch wins,
Sprout publishes raw captures and numbered statuses in input order and exits
0 if all succeeded or 1 on any failure, including incomplete capture. Each
pipe retains at most 64 KiB. If the timer wins, Sprout cancels unfinished
requests, publishes no partial results and exits 124. Usage, timer or host
errors exit 2. The timer starts on its worker, not at CLI startup. Cancellation
waits for the [worker host](batch/README.md) to stop and reap direct children;
it does not kill arbitrary descendants. This is not a hard wall-clock bound.

## Exprc

```sh
"$bin/exprc"
```

The [direct evaluator and stack VM](exprc.sp) compute `1 - (6 * 7)` as
`-41` and a one-element stack containing `-41`. The sample is not the proof.
For every expression `e`, continuation `k` and stack `s`, `correct` proves
`execute(compile(e, k), s) ~= execute(k, push(eval(e), s))` by structural
induction. With `Halt` and an empty stack this gives the example's comparison.
The two semantics share arithmetic. This does not verify the Rust interpreter.
Exprc uses no platform or host capabilities.

## Reproduce the evidence

```sh
mise run test
# Both comparisons use the application binaries built above.
python3 examples/utf8check/differential.py
# Optional: make node-semver 7 available to Node's require('semver').
node examples/semver/differential.cjs
```

The [proof tests](../crates/sporec-driver/tests/language/examples.rs) check
originals, equivalent rewrites and deliberate faults. Reuse a witness for a
different core, reverse a chunk or swap VM operands: each is rejected before
execution. A wrong UTF-8 range can still type-check. Try widening the first
continuation after `ED` from 159 to 160 and run `spore test examples/utf8check`.
The Python check exercises actual files. The Node comparison excludes prefix
normalization and numbers beyond the reference library's limits.

For a local throughput measurement, time the bundled executable:

```sh
time "$bin/utf8check" < /dev/null
dd if=/dev/zero bs=65536 count=1 2>/dev/null | time "$bin/utf8check"
```

Compare several runs on the same machine. Both include startup and loading the
checked image, not source checking. The second also scans 64 KiB of ASCII.
