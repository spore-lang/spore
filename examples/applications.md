# Run a release check in Spore

Start with `spore` on Unix. The three CLI projects include registry locks.
Only the fetch step below needs Git. No application requires Rust source or a custom launcher. To build the toolchain itself
from this checkout, use `cargo build --release --locked -p spore` and
`export PATH="$PWD/target/release:$PATH"`.

From the repository root:

```sh
for app in examples/semver examples/utf8check examples/sprout; do
  spore fetch --locked "$app"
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
`spore` installation.

The three command-line applications lock the same [basic-cli release](semver/spore.lock).
Only the first fetch needs the network. Application logic is in Spore.
The [Unix provider](../crates/spore-batch/src/cli.rs) implements stream I/O,
handles, timers and process grants. [Permissions](platform/README.md#run-a-unix-basic-cli-application)
are off by default. Supply the same flags to `spore run` for development:

```sh
spore run --allow-argv-read examples/utf8check -- README.md
spore run --allow-argv-exec '1,:::' examples/sprout -- 5 /bin/echo hello
```

## Build machine code

`spore build` produces a native executable. The application selects a platform
that defines its interface to the host. The launcher chooses a provider and
grants access to host resources. [Follow one write](write-cli/README.md#follow-one-write)
to see how the pieces fit together.

Run the same source with the same permissions in both modes.

```sh
spore run examples/semver -- compare 1.0.0-rc.2 1.0.0-rc.10
spore run --interpret examples/semver -- compare 1.0.0-rc.2 1.0.0-rc.10
```

`spore` checks the resolved module graph and the provider interface before
[lowering the program](../crates/sporec-codegen/src/aot/managed.rs). Cranelift
emits functions for the current machine. They call a [prelinked runtime](../crates/spore-batch/src/app/main.rs)
for arbitrary-precision integers, closures, tasks and host operations. The
application contains machine code and constants. The compiler selects the
smallest prelinked runtime whose text reservation fits the header, code and
constants. The available sizes are 256 KiB, 4 MiB, 16 MiB and 32 MiB. A build that
exceeds 32 MiB or uses unsupported code fails without falling back to the
interpreter. The [native cache](../README.md#sharing-native-builds-across-checkouts)
is on by default on Unix and can reuse a warning-free build across checkouts
before type checking. Spore
fingerprints the toolchain at build time. Each invocation still reads the
resolved inputs, including proofs, and checks the provider and grant rules
against the cache key. `spore run` keeps the verified entry in use until the
child exits. `spore build` always writes an
independent file, so editing the output cannot change a later run.

### Map independent byte chunks

Use `List.map(step, xs)` for ordinary list transformations. For expensive
independent work, `List.parallel_map(step, xs)` has the same pure definition
and returns results in input order. Both reject effectful callbacks. The
interpreter evaluates the source definition. Native code can run a direct
call on separate workers when `step` is a compiled function with no captures
and both element types are `List[Byte]`. Each worker has a private runtime
without host capabilities. Calls inside a worker run sequentially.

The current implementation considers 2 to 128 chunks totaling at least 64 KiB.
The runtime checks available parallelism once and uses at most eight workers
or one per chunk, whichever is smaller. In each direction the transfer limit
per call is 8 MiB of compact bytes plus 131,072 linked list cells. Workers
split the output allowance evenly. These limits cover data transfer only.
The callback can allocate more memory while computing a result.

With one slot, unsupported representations, or insufficient transfer space,
the call uses the source definition. A fallback can repeat pure work after
the workers finish. Errors follow the same right-to-left evaluation order
as `List.fold_right`.

## Export a pure function

The experimental `sporec` commands below export a single pure function for
another program to call. They support first-order `Int`, `Bool` and `Unit`
computations with checked signed 64-bit arithmetic and no platform I/O.

### Call a native scalar function from C

Use fresh output paths for the native object and the standalone example.

```sh
cargo build --locked -p spore --bin sporec
target/debug/sporec build --object examples/calendar.sp -o target/calendar.o
target/debug/sporec build examples/calendar.sp -o target/calendar
target/calendar
```

`--object` emits a relocatable object containing machine code for the current
host. It exports `spore_main` with the C ABI. The compiler generates no C
source for the function and needs no `cc` for this step.

For `calendar.o`, declare `int32_t spore_main(int64_t *out)` in the caller
and link it with the object. A successful call stores `146097` in `*out`.
For a two-argument `fn main(x: Int, y: Int) -> Int`, call `int32_t spore_main(int64_t *out, int64_t x, int64_t y)`
with a writable result slot. Status 0 means success (`Bool` uses 0/1 and
`Unit` uses 0). Status 1 means arithmetic failure. Ignore the slot on failure.
See the [external caller tests](../crates/spore/tests/native.rs).

Without a target flag, `sporec build` uses `cc` to link its object with a
[small C launcher](../crates/sporec-driver/src/entry.c) for a no-argument
entry. The scalar cache reuses individual functions and resolves relocations
for each new object.

Out-of-range signed 64-bit constants fail compilation. Out-of-range intermediate
results fail at runtime. Remainders remain nonnegative. For unbounded integers
use `spore build` or `sporec build --managed` for a script. `sporec run` is
the reference evaluator.

### Export a scalar function to WebAssembly

`sporec build --wasm` uses the same pure scalar subset and checked arithmetic
as `--object`. It emits a standalone module without imports, linear memory or
a host linker. No Spore installation is needed to run the result.

```sh
target/debug/sporec build --wasm examples/calendar.sp -o target/calendar.wasm
node --input-type=module <<'JS'
import { readFile } from 'node:fs/promises'
const { instance } = await WebAssembly.instantiate(await readFile("target/calendar.wasm"))
const [status, days] = instance.exports.spore_main()
if (status !== 0) throw new Error("arithmetic failure")
console.log(days.toString()) // 146097
JS
```

The only export, `spore_main`, takes one `i64` for each explicit `Int` input
and returns two values `(i32 status, i64 result)`. In JavaScript, pass
`BigInt` inputs in the signed 64-bit range. Check the status before reading
the result. On success (0), `Bool` uses 0 or 1 and `Unit` uses 0. Overflow
returns status 1, including inside a helper or a comparison. This target
does not compile managed applications or expose platform capabilities.

### Process columns of inputs in WebAssembly

Use `sporec build --wasm-batch` for multiple calls to the same checked
function. It retains `spore_main` and adds two exports, `memory` and
`spore_batch(n: i32) -> i32`. This target can emit standard WebAssembly
SIMD instructions. Use `--wasm` for a scalar-only host.

The caller owns memory, initially one 64 KiB page. Starting at byte zero,
store one column per argument, followed by a status column and a result
column. Each column contains `n` little-endian signed 64-bit words. Grow
memory before creating views. Refresh them after any further growth.

```sh
echo 'fn main(x: Int, y: Int) -> Int { x + y }' > target/add.sp
target/debug/sporec build --wasm-batch target/add.sp -o target/add.wasm
node --input-type=module <<'JS'
import { readFile } from 'node:fs/promises'
const { instance } = await WebAssembly.instantiate(await readFile("target/add.wasm"))
const { memory, spore_batch } = instance.exports
const n = 3
const view = new DataView(memory.buffer)
const get = i => view.getBigInt64(8 * i, true)
const inputs = [1n, (1n << 63n) - 1n, -5n, 2n, 1n, 4n]
inputs.forEach((v, i) => view.setBigInt64(8 * i, v, true))
if (spore_batch(n) !== 0) throw new Error("batch exceeds memory")
for (let i = 0; i < n; ++i) {
  console.log(get(2 * n + i) === 0n ? get(3 * n + i) : "overflow")
}
// 3n, overflow, -1n
JS
```

The count is an unsigned memory32 length. A return value of 1 means the
layout does not fit. Memory is unchanged. Zero rows succeed. On success
(0), check each row's status independently. Arithmetic failure sets the
row's status to 1 and its result to 0. All other rows keep their own values.

The compiler can combine two rows of a bounded pure expression using
`i64x2`. It checks signed addition and subtraction and only multiplies
lanes whose inputs fit in signed 32 bits. A range check failure resumes
scalar evaluation at the same row. Division, remainder and expressions
exceeding the compiler's inlining budget use the scalar loop throughout.
After a scalar fallback the next row can pair with its successor.
A single remaining row always uses the scalar entry.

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
The two semantics share arithmetic. This does not verify Spore's native backend or interpreter.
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

For a local throughput measurement, time the standalone executable:

```sh
time "$bin/utf8check" < /dev/null
dd if=/dev/zero bs=65536 count=1 2>/dev/null | time "$bin/utf8check"
```

Compare several runs on the same machine. Both include startup and loading the
checked image, not source checking. The second also scans 64 KiB of ASCII.
