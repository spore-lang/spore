# Spore Examples

Start with the [applications and their guarantees](applications.md) to
run a release check, validate raw input or try the verified stack compiler.
Use `spore fetch` with Git to obtain pinned packages. After that, `spore`
alone can build and run the examples. The executables require neither tool.
Use `spore run --interpret` for a reference result instead of native execution.
To trace a call from an application through its platform and provider to the
host, start with [write-cli](write-cli/README.md). The separate
[Web Worker example](web/README.md) uses a development tool to package a
`basic-cli` project and its runtime as WebAssembly.

Run these commands from the repository root with Rust 1.95. Each file
in the table contains its own entry point. For multi-file applications
see [Platform projects and event loops](platform/README.md) and the
[Unix process and CPU report](batch/README.md). The report imports a
[reusable stream package](streams/src/stream.sp).
The [format examples](formats/README.md) use local Spore packages to decode UTF-8,
parse TOML and JSON, and audit translation identities against a documentation report.
The [binary field tests](formats/src/binary_test.sp) read a little-endian triangle count
and check the expected size of a binary STL file.

```sh
cargo run --locked -p spore -- check --verbose examples/algebra.sp
cargo run --locked -p spore -- run examples/algebra.sp
```

| File | Expected value | What to inspect |
| --- | --- | --- |
| [calendar.sp](calendar.sp) | `146097` | Days in a Gregorian cycle. [Call this native function from C](applications.md#call-a-native-scalar-function-from-c) |
| [grow.sp](grow.sp) | `42` | A proof that the result is one greater than the input for every integer |
| [tick.sp](tick.sp) | `23` | A shared cell and a purity-polymorphic callback |
| [products.sp](products.sp) | `(12, 12, 12)` | Strict tuple construction and reuse across arms |
| [tasks.sp](tasks.sp) | `41` | A pure task that completes without requests |
| [driver.sp](driver.sp) | `(12356, 10)` | Two suspended components and a release before the continuation |
| [cancellation.sp](cancellation.sp) | `(19, 197)` | The same timeout wins twice, but only one acquisition needs cleanup |
| [plan.sp](plan.sp) | `(125, 1253, 3)` | A first run that hands back a task after cleanup and a second run that executes it |
| [counter.sp](counter.sp) | `1` | A structural decrease through the receiver of a method |
| [cyclic_graph.sp](cyclic_graph.sp) | `42` | Explicit `cyclic type` nodes, `rec { ... }` graph construction, and deterministic SCC reclamation |
| [byte_buffer.sp](byte_buffer.sp) | `(255, 256)` | A little-endian header, an immutable snapshot and a later write through an alias |
| [projection.sp](projection.sp) | `7` | A parent view, a definitional equality and an erased proof |
| [paths.sp](paths.sp) | `9` | A dimension lambda applied at the right endpoint |
| [algebra.sp](algebra.sp) | `41` | Three dependent structures with checked, erased laws |
| [monad.sp](monad.sp) | `(Option[Int].Some { value: 41 }, Option[Int].None {})` | A higher-kinded family, its bind laws and functor laws by function extensionality |
| [exprc.sp](exprc.sp) | `-41` and a stack containing `-41` | Direct evaluation and a proved compiler to a stack machine |
| [float_bounds.sp](float_bounds.sp) | `Enclosure[tenth].Bounds` with bit patterns `1036831948u32` and `1036831949u32` | Round outward from `numeric.F64` to `numeric.F32` and store erased evidence that the interval contains the input |
| [directory.sp](directory.sp) | `true` in an accessible directory | Explicit Unix host access, described below |

## Observe which computations run

In [products.sp](products.sp), each call appends a digit to a mutable
log and reports whether the digit exceeds one. Both calls run once before
matching, whether the pair appears directly in `if`, is bound to a name,
or is shared across `match` arms. Use nested `if` to skip the second call.
Ordinary `let` destructuring must cover every possible input. Use
`if` or `match` for a pattern that can fail.

## Run a bracketed task

In [driver.sp](driver.sp) the acquisition submits 1. Request 2 returns
2. Request 3 completes the pair before the first pattern fails and the
body returns 4. The driver completes cleanup 5 before the continuation
can submit 6. The log is 12356 and the result is 4 + 6.

A `task` block builds ordinary library data. Each `await` sequences a
task on the selected path. Only `task.run` invokes the driver's runtime
operations. The executor registers a fresh ticket before each ordinary
or cleanup submission. The driver keeps that ticket and returns it with
the dependent reply. See [driver operations](platform/README.md#implement-a-driver)
for cancellation and buffered completions.

In [plan.sp](plan.sp), `Task.request_then` uses the response to request 2
to construct a new task at a higher result level. The first run releases
the resource before handing back this plan. Only a second `task.run`
submits request 3. The log grows from 125 to 1253.

`Race` advances the left branch first. An immediate left result skips
the right submission. A pending left request and an immediate right
result require a cancellation. If a sibling completes during a release,
the executor checks and buffers the reply until the cleanup finishes.
A buffered acquisition still needs release when its branch loses.
`All` submits the initial requests in input order before polling and
returns the results in input order. A host can suspend while waiting
for a cancellation acknowledgement or a release. The [same executor](../crates/spore-rt/src/task.rs)
also handles a blocking driver.

## Cancel an acquisition

```sh
cargo run --locked -p spore -- run examples/cancellation.sp
```

In [cancellation.sp](cancellation.sp), a simulated host leaves an open
request (`1`) pending. An immediate timeout wins the race. The executor
asks the host to cancel (`9`). What if it already opened the resource?

| Host reply | Log | What happened before `task.run` returned |
| --- | --- | --- |
| `Cancelled` | `19` | The open never took effect. There was nothing to close. |
| `AlreadyCompleted` | `197` | The host returned handle `7`. The executor submitted its release and waited for the reply. |

Neither run submitted the use request (`2`). Try changing the handle in
`AlreadyCompleted` from `7` to `5`: only the last digit of the second log
changes. The driver controls the timing and replies, so the experiment
needs no files or real clock. See [what the model proves](../docs/verification.md#cancellation-and-cleanup).

## Check a proof before erasure

[algebra.sp](algebra.sp) gives small types as objects and functions as
arrows. The carrier of the endomorphism monoid is `c.Hom(a, a)`. Its unit,
multiplication and laws come from that particular category and object.
The identity functor transports the composition of doubling and incrementing
to the same category. At `20` the composite produces `41`.

Try replacing `c.left(a, a, f)` with `c.right(a, a, f)` inside
`endomorphisms`. The endpoints involve different compositions for an
abstract category. Checking fails even though neither proof occupies a
runtime field. Conversely, an erased parameter does not excuse skipping
an effectful argument. Such arguments still execute once in source order.

## Read directory metadata

```sh
cargo run --locked -p spore -- check examples/directory.sp
cargo run --locked -p spore -- run --allow-file-read examples/directory.sp
```

The second command opts into obtaining the current directory, canonicalizing
paths and inspecting directory metadata with the process's permissions on
Unix. It does not confine paths to the project tree. The interface has no
write operation. The entry requires a value of type `os.FileRead`. Without the
flag execution fails before any request. A program can also construct a
record of its own to simulate filesystem calls. Directory paths are byte lists. Text paths enter
through the embedded library's private UTF-8 encoder.

## Checking boundaries

- Each import binds one private module name. For example, `import service;`
  looks up `service.sp` next to the caller. Write `service.read()` to call its
  public function. Member paths, aliases and visibility modifiers in imports
  are syntax errors. Projects assemble a snapshot from [locked registry,
  Git and local packages](platform/README.md#package-sources). The in-memory
  driver requires all source files, not separately compiled interfaces.
- Non-cumulative universes use arbitrary-precision offsets and finite maxima.
  `Task.bind` currently keeps input and result in the same universe.
  Higher-order inference and conversion are
  conservative. Unknown solutions, incomplete terms and ambiguous overloads
  cannot become executable code by picking an arbitrary candidate.
- Structural recursion uses size-change relations, including mutually
  recursive calls. Explicit `decreases` accepts natural measures and
  lexicographic tuples when each recursive edge has a verified decrease.
  The checker reduces transparent computations and compares sums of
  nonnegative terms. It does not search for arbitrary well-founded relations.
  Recursion without a termination certificate requires `~>`. An unproved
  explicit measure is an error even on a runtime arrow. A runtime entry
  can run forever.
- The library implements UTF-8 in Spore over the fixed pure primitive
  `Str.scalars`. Only `task.run` invokes the shared task executor. The
  selected platform may additionally bind public runtime signatures
  from its own private host module. This adds no
  conversion rules. [Host linking](platform/README.md) documents the
  checked data types and the obligations left to native code.
- Coverage, strict positivity, path coherence and erased demand are checked
  on the elaborated program. Ordinary pattern bindings must be exhaustive.
  The conversion procedure bounds speculative unfolding of recursive terms.
  Passing these checks gives prototype evidence, with no machine-checked
  correspondence between the Rust compiler and a mathematical semantics.
- Structural dimensions support endpoints, compatible boundary systems,
  grouped and partial application. The interpreter handles the supplied
  identity and path primitives. It exposes no general user-defined Kan
  operations or univalence rule.

## Check the laws of a family

In [monad.sp](monad.sp), `[a] => Option[a]` supplies the whole type family.
The input and output types of `bind` may differ. Its three laws use the final
implementations of `pure` and `bind`. Both functor laws are equalities of
functions. The identity law uses `funext` with the right unit proof. The
composition law checks both constructors under the pointwise binder.

Change the body of the `Some` arm in `chain` to `Option[b].None {}`.
The code still returns an element of `Option[b]`, but `left` no longer
checks. The runtime can omit the law fields only after that check succeeds.

## Reproduce an observation

```sh
printf '%s\n' '{"stage":"dynamic","source":"static answer = 6 * 7;","bindings":["answer"]}' \
  | cargo run --quiet --locked -p sporec-driver --example observe
```

The [observer](../crates/sporec-driver/examples/observe.rs) reads
one JSON request per line. It reports syntax, signatures, warnings, errors
and requested values. The example returns `"42"` in `values.answer`.
Callers compare the observations with their own expectations. Neither
expected results nor case identifiers enter the compiler.
