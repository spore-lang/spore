# Rust Conformance and Agda Replay Runners

This directory holds the Rust compiler's black-box conformance runner and Agda
observation replay harness against a local checkout of
[`spore-lang/spore-spec`](https://github.com/spore-lang/spore-spec).

[CI - Tests](../../.github/workflows/ci-tests.yml) calls the
[conformance workflow](../../.github/workflows/ci-conformance.yml) once per
pull request or merge group. The test gate requires the complete catalog to
pass with `observe`. On every push to `main`, CI - Tests runs `observe_native`
(built with `--release`) against the same specification. After a queued merge
it repeats `observe` only when Rust cache inputs change. Other pushes and
manual runs of CI - Tests run both observers. Use the Conformance workflow
to run either or both observers on demand.

An empty catalog or any failed or uncovered claim fails the job. Download
the `conformance-<observer>` artifact for individual observations. These jobs
are separate from workspace tests and the selected Agda replays below.

During `v0`, pin the `spore-lang/spore-spec` checkout to a fixed release tag
or an exact commit while implementing changes ahead of a release. CI uses
[`80d1c7d`](https://github.com/spore-lang/spore-spec/commit/80d1c7dd767590e3a64455ea576c0b8be919c923)
for the numeric and scalar contracts and the expanded type of `Rat.NonZero`.
The earlier `v0.1` catalog predates these contracts. Upgrade the pin explicitly.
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

## Replay signed dependent folds

On an Apple Silicon Mac, use the [native replay](native/README.md) with the
specified checkout. It checks each selected fold inside its real caller,
reconstructs the native instruction and constant tables from a signed
managed executable, and connects the source answer to the entry point.

```bash
SPORE_SPEC=/path/to/spore-spec mise run replay:native --keep
```

## Replay dependent expression trees

Use a trusted local `spore-spec` checkout with `Cartesian.ExpressionAudit`,
`Cartesian.RecursiveKernel`, `Cartesian.ProgramKernel`, `Cartesian.ProgramFields`,
`Cartesian.ProgramMotive`, `Cartesian.ProgramTree`,
`Inference.Program.SourceCertificate` and the corresponding conformance
cases. This opt-in task is independent of the pinned catalog. It discards
inherited Agda interfaces and checks `SourceFolds`, `ObservedCalls`, each
batch in `ObservedPrograms/`, the complete `ObservedPrograms` index,
`ObservedEliminations` and `ObservedSources`. The processes share only
interfaces produced by this run. They use safe mode and the same heap
limit. Every module must pass.

```bash
SPORE_SPEC="$(cd ../spore-spec && pwd)" mise run replay:calls
```

Add `--keep` to retain the verified modules and their proof dependencies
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
every pair of types in both directions with `Checker::compare` and does the
same for the terms when the types agree. Only `Equal` makes `Checker::equal`
succeed. Readback also distinguishes a mismatch from a stopped search and
fails the replay on exhaustion. A mismatch between siblings can be valid.
Two local proofs of the same `Id`, for instance, can have distinct values.

`ExpressionAudit` checks the table of positions, classifiers and normal
forms. `Between.verified` recovers a typed conversion from the structural
comparison. For example, the lists at positions 196 and 390 in `audit124`
differ only in the spelling of the last element, `keep(y)` versus `y`.
One unit per operand suffices for the structural check at length 64. The
earlier depth check fails at 48 and succeeds at 65. The numbers describe
the implementations and impose no length limit on the language.

The [conversion guard](../../crates/sporec-typeck/src/normalize.rs) spends
no allowance on unchanged constructor fields. Each operand has its own
counter. On its last unit, an operand can still descend into actual children
of an exposed head no taller than its input. This makes progress even when
both sides rebuild a list recursively. Eta and renaming can produce new
terms and always consume available allowance. Syntactic identity still
succeeds at zero. The independent head reduction and alias limits remain.

The compiler also tests a long list passed through a local alias. One
simultaneous substitution can turn `x` into `y` and a second one can turn
`y` into `Int`. The checker reuses only subtrees the current substitution
left in place. Shadowing a key starts a separate substitution. The height
table is independent and borrowed only while the measured roots are live.
The Rust tests cover sharing, stack growth and release of field origins.
The Agda replay checks the observed terms and conversion steps.

### Recursion on a known list

The [recursive readback](../../crates/sporec-typeck/src/replay_calls/readback/recursive.rs)
recognizes two pure clauses over `List[Int]`, returning `[]` or rebuilding
an item with a recursive call on the original tail. It checks binder
positions against the parsed caller, checks the three comparisons needed
by `refl`, and records the actual inputs, weak heads and both counters
inside `Checker::conv` for the forward comparison. Each new pair must be
the residual call and literal tail from the preceding step. This recorder
exists only in the test build. The harness reruns the checker's flow analysis
on the same image to extract the unary self-edge. For a rejected caller it
requires a type error in the witness and checks the declaration separately.

Agda checks this edge, both endpoints, the witness, the reduced elements,
the before and after heights and the counter sequence down to the empty
clause. The left counter stops decreasing at one and the right stays at its
initial value. `CopyKernel.proof` interprets the witness after arbitrary
kernel substitution. `CopyKernel.commutes` compares substitution before
and after list induction. Both use the same positions as `Copy.verify`.

The first-order theorem needs specified equations and termination for calls
reachable from the two operands. The source replay covers uniquely resolved
pure first-order calls, small type parameters, lists, `Id` indices and
witnesses, and one source guard with potentially many clauses on a path
projection. Acyclic definitions export projections or empty lists. The
recursive case above has its own checked equations. The parser, projections
and arbitrary Rust executions, including opacity, general recursion and
the independent head reduction limit, remain outside this correspondence.

### Pattern matching and higher-order recursion

The reader writes a module for each source. Programs with the same
number of concrete declaration slots share `ObservedScope/Size*.agda`.
It instantiates the replay vocabulary and return syntax at that size.
Each program still provides its own definitions, matrices, observations
and proofs. It imports only the parts of the branch and result modules
needed for replay.

Checking every program in one process keeps all their specialized
proofs in memory. The reader splits the list of imports into
`ObservedPrograms/Batch*.agda`, with up to 40 cases per batch. A fresh
process checks each batch, including its rejection cases. Finally,
`ObservedPrograms.agda` imports the complete list using the interfaces
from those runs.

The [program reader](../../crates/sporec-typeck/src/replay_calls/program.rs)
pairs parsed declarations with elaborated definitions. It checks nominal
names before encoding sums of products, matches binder positions against
fresh keys and retains written list specializations on patterns. The
projection accepts ordinary pure definitions with a single group of
explicit parameters. Direct calls keep the argument list in source order.
Agda relates a nonempty list to successive unary applications. A nullary
call enters the body in an empty environment. It leaves the call edge
in the graph even when the matrix has width zero. Both a direct loop
and a mutually recursive pair of nullary definitions fail the descent
check.
An ordinary two-case tree can have one field of type `I -> Tree`.
The reader consumes fields in written order. It checks each name against
the elaborated pattern, removes the selected column and leaves the others
in declaration order. In `match-interleaved-callback`, the third field
comes first. A failed list test on the last input skips `test(false)`.
Both reducers select rows `1, 0, 1, 0, 1`.
For a tuple literal with an inserted view, the reader requires both
projections of that same literal in order. Swapping a projection,
reusing one or applying another coercion fails the readback.

The test build projects direct edges from the checker's flow solver.
Only the entry function of a contextual instance represents the original
declaration. A nested lambda has its own parameter positions. The reader
checks each observed row against the caller's arity and each column
against the callee's. Smaller arities use unknown padding. Agda derives
the width from the definitions and checks every claimed link against
the corresponding argument. Packing and unpacking a value preserves its
origin. Only a further descent can supply a new strict link. Acquiring a
named callback needs an edge valid for any later arguments.

In `recursive-alternating-lists`, the tail moves to the other position.
The square of the call matrix decreases on both list inputs. In
`recursive-reset-loses-descent`, the second position receives a tail
but never supplies the next input. Squaring loses every link. The test
build records the idempotent matrix that triggered rejection. Agda
checks that this matrix occurs in every closed extension of the direct
edges and has no decreasing diagonal. Hitting the checker's search
limit cannot supply that evidence. A direct self-edge with no strict
links also refutes the projected order. Neither result proves divergence.

The reader records each lookup and each committed arm in order, then
reads all demanded fields through the same log. A guard can request a
definition and still fail before its arm commits. The reader runs
`Checker::compare` in both directions on each of the three pairs. An
exhausted comparison cannot decide a source obligation. A callback may
ignore an argument, so the strict proof machine
can visit more branches. Agda derives a demand evaluation from that run
and checks the entire sequence against the demand evaluation. An explicit
field wildcard forces its head. An omitted field in `...` stays suspended.
In `match-multi-case-fields` only the third input needs to call `test`.
The selected rows in order are `2, 3, 1, 3`, counting from zero.

Field order can determine whether a comparison on an open term is
blocked. In `match-tail-before-open-head`, testing the tail of `[x, 1]`
against the empty list fails before inspecting `x`. In
`match-open-head-before-tail`, the test of `x` against zero comes first
and blocks. Substituting any integer for `x` gives the same result in
both programs. The replay derives `Test.Pointwise` and refutes
`Test.Claim` for the latter program. It cannot turn pointwise agreement
into a kernel witness for the rejected source.

Ordinary case types can also be inputs to a branch proof. Closed probes
use the checked field headers and reconstruct each case in declaration
order. In `recursive-record-motive`, forwarding a callback zero times or
once returns the same field. Agda infers a search depth of three from
the outer case and two list constructors. An arbitrary list tail remains
symbolic. The wrong-field variant has the same endpoints but returns a
different integer as its witness.

The [return reader](../../crates/sporec-typeck/src/replay_calls/program/returns.rs)
retains every pattern, guard and lexical binding. An application of
`refl` or the declared callback contributes its actual operand. A tail
call contributes the declared result index at its own arguments. A
match inside an operand still counts as one application. A match
returning two applications has two sites.
The [test recorder](../../crates/sporec-typeck/src/replay_calls/program/local.rs)
observes each original source span just before `Checker::expect`. It
compares both endpoints to the elaborated argument in that very scope,
in both directions. It orders visible and shadowed slots by creation
number and checks their names against each source binder group before
erasing the names. This catches a swap even when both slots have the
same type. Agda obtains the local telescope from the typing derivation
of the witness. The reader rejects exhaustion, a gap in the visited
prefix, inconsistent repeat visits or a first discrepancy outside the
reported leaf. Only the observed test world installs the recorder.

Agda reconstructs the source paths and checks each visited comparison
in the open branch environment. Conversion can follow a common reduct
or compare two suspended matches by congruence. In the latter case
`Congruence` checks the tests and bodies in the same binding positions.
`Continuation` retains both the retry and the pending consumer. An
unresolved comparison or exhausted search cannot justify acceptance.
In `match-suspended-fallback`, all three occurrences of `single(xs)`
wait for the same list. Replacing the witness argument with `single(ys)`
changes the state. For `xs = []` and `ys = [1]` the endpoints give 9 and
the witness gives 1. Agda computes both decisions before comparing
them with the recorded booleans.

When comparing suspended heads, [Alignment](../../crates/sporec-typeck/src/normalize.rs)
opens both binders with one fresh local. Each later guard and dependent
domain sees only the preceding pairs. Unfolding a recursive body can
reintroduce a binder with its original key. Reusing that key for an
outer argument would capture it. In `conversion-recursive-binders`,
two unfoldings of `rotate` use two guards to bind `first` and `second`
from singleton lists before passing `tail, first, second`.
In `conversion-captured-recursive-argument` the tail receives `second` twice.
The driver checks acceptance and rejection with the endpoints in both
orders. Agda uses `Congruence.fresh` to lift each comparison to every
successful binding of the pattern.

The open probe also compares all three pairs outside the local sites.
In `recursive-id-reordered-inputs`, comparing `keep(xs, seed)` with
`hold(seed, xs)` first compares `identify(seed)` against `seed` in
the empty arm. The nonempty arm repeats the question on a fresh tail.
The final comparison runs out of credit inside the empty arm. A test-only
trace records the actual branch indices and both remaining credits. The reverse direction must follow the same
path. `Probe.verdicts` recomputes this path with the suspended-head
search. This diagnostic covers a chain of matched branch bodies.
Any other exhaustion fails the replay. A cutoff never counts as a
mismatch and never discharges a conversion. The proof of the equation
uses the checked recursive call.

The three `match-guard-continuation` cases all stop on the same
unknown flag. The two endpoints must still apply `mark` after `pick`
returns. Omitting that call in the witness fails open conversion even
when `mark` tests 7 and sends every integer to itself. In that case
Agda proves agreement at every concrete input. Changing just the result
at 7 to 8 gives a counterexample at `[7]` with the flag on. The four
fixed samples miss this difference.

In `match-open-record-items-first`,
the first leaf succeeds. In the second leaf the flag is false but the
list is unknown. Testing the list first blocks both comparisons, even
though every concrete input gives the right result. The replay refutes
the implication from all exposed instances to open conversion. Testing
the flag first in `match-open-record-enabled-first` instead discharges
all four leaves. The ordered theorem uses the open checks and a
completion certificate. The proof for an exposed arm has a separate
obligation since moving that arm may change which tests run.

On rejection the reader elaborates the three index expressions in copies
of the original telescope. For a counterexample it exposes the reported
arm even if an earlier arm shadows it. Four concrete inputs exercise the
Rust reducer. If one fails, Agda checks that very input, its typing and
the three executions. When they all agree, Agda must find a typed
counterexample independently. For example, prefix lists of `[0, 1, 2]`
miss a wrong constant second element of `1`. The list `[1, 0]` exposes it.

For each enclosing match the reader moves the selected row together
with its tests and body. A catch-all still follows any earlier
unguarded integer or Boolean literal tests. The remaining rows keep
their relative order. `rowOrder` records the original zero-based numbers
used to build the reordered witness. Agda derives the permutation by
adjacent swaps in `Exposure.reorders` and applies those same swaps to
the numbers. Even if two branches return identical data, interchanging
their reported positions fails the replay.

The same rule applies inside a module boundary. In
`match-private-repeated-guard`, the client cannot unfold the recursive
`any` called by `flags.test`. In `match-private-shadowed-result`, the
second test of the very same flag protects a wrong operand. The original
tree returns the correct index for every input. Moving the rejected arm
at path `[1, 0]` to the front changes the answer at `true`.
`Branch.ProbeAt` uses the original client with the **exposed** witness
and its own typing derivation. `Branch.separates` proves that the
counterexample distinguishes the two runs on the same input.

The other kind of refusal has **no** such counterexample. For
`recursive-dependent-guard-locally-blocked`, the guard `even(rest)` and
the next pattern imply at least one more item. That item will replace
the seed. The open comparison of the first dependent argument still
fails. Agda proves agreement on every assignment by partitioning the
input shapes and checking the remaining guards. Replacing the guard by
`even(xs)` in `recursive-dependent-guard-wrong-result` lets `[0, 1]`
reach the bad call with an empty suffix. The declared index is `1`
and the supplied one is `0`.

`Family.Ordered.proof` inhabits the kernel `Id` between independently
computed fields. `Natural.commutes` relates all three fields to source
executions after substitution. `AtSite` works at any position in
`Open.leaves`. Each binding extends the local telescope at its head.
The witness uses all local slots. The endpoints see only the original
arguments recovered from that assignment. `AtSite.agrees-with` compares
the result with the ordered witness and every verified exposure.
`AtSite.sample` checks closed data. Higher-order values can supply their
logical relation directly through `AtSite.instantiate`.

For each site, `Examples.evidence` requires a typed local assignment or a
proof that no substitution can satisfy the equations used there. In the
first case Agda checks the local telescope and the actual equations at
candidate inputs. In the second, `Facts.Compare.inconsistent` uses
determinism and a visible execution to rule out a required literal
at every substitution. An unsuccessful search proves neither case.
`Local.unselected` rules out a run selecting an inconsistent site.
`Examples.reached` gives a sample for every site selected in a run.
Having a sample alone leaves the order of preceding arms open. The
kernel proof is independent of these checks.

In `recursive-guard-motive` the guard pairs a flag with the tail of
a list. Its successful branch passes a captured item through a recursive
callback. The fallback has only the original pattern bindings.
Dropping the flag from the proof guard gives a counterexample on
`[1, 0]` with the flag off. Both endpoints return the first item while
the witness returns the second.

A tuple assembled from existing locals can refine those same locals.
In `match-shared-list-alias` the second field aliases the original list
through a let. The two input lists may vary independently. A saved
runtime read in the other field still refers to its own stored value.

A pair can also be a single caller parameter. In `match-pair-motive` the
left endpoint matches the pair directly and the right one first binds
its two components. The checker reconstructs the pair in the successful
arm, including the instantiated inner case. In `match-pair-fields-distinct`
two lists get the same concrete probes. The symbolic partition keeps their
heads independent and the counterexample assigns `[1]` and `[0]` to them.

The reader keeps local definitions when it removes a terminal `refl`.
A destructuring `let` must correspond to one unguarded arm. In
`match-let-bound-pair`, the binding `(let right, let left)` shadows both
parameters. The new `right` still denotes the original left component.

In the pure model, `Refinement.recover` reconstructs the subject of any
successful pattern test. `Refinement.restore` consumes bindings and saved
projections in field order, leaving the caller's variables intact.
`Equation.enter` repeats the test after simultaneous substitution.

The Rust checker can orient a branch equation as `p = (g, a)`. It uses
earlier pure bindings for known fields and keeps the origins of neutral
projections for Kan checking. This lets `g(a)` constrain the carrier
supplied alongside that callback. The driver tests cover these constraints
and saved runtime values separately from the pure replay.

In `recursive-callback-composition`, passing `x => use(use(x))` around a
recursive loop can give the same lexical lambda two self-edges. The inner
call preserves `x`. Both calls enter a function already saved in the
closure. The flow solver keeps both calls and marks a strict decrease on
the separate `Closure` diagonal. This requires a direct read of a pure
function parameter from the declaring function and the same lexical
binding at capture and call. An alias, a shadowing binder or a runtime
callback cannot supply that evidence.

The [test projection](../../crates/sporec-typeck/src/termination/flow/replay.rs)
records that diagonal at every local call, including its absence. Instances
of the same site must agree. Agda recovers each declaration slot from the
typing derivation, including the `let` in `recursive-callback-exchange`.
`strictCalls` links the site to the smaller callee after any substitution.
For a terminating group, `Verified.Total.operands` supplies the two
argument runs before choosing a later substitution. `contextual` preserves
conversion of observable results under any common continuation. The
substitution acts on the original stack. A new caller can use values
outside its image.

The reader also exports cyclic components of unary closures calling
captured parameters. Each solved matrix stays in its own component,
with the argument first and the closure second. The solver can merge
several sites with the same caller, target and matrix. The reader
therefore keeps every candidate with the observed caller and matrix.
Agda checks all four cells against each candidate. In
`recursive-callback-exchange`, both `right(x)` and `left(y)` read the
nearest variable. Only the former passes the original argument.

`Cycle.applies` uses the saved value and the argument run to derive
the actual step into the callback and its descent after substitution.
`Cycle.well-founded` uses the same size-change checker as named calls.
The replay rejects unsupported mixed components. The Rust solver supplies
the target sets, candidate associations and component partition.

Only the exact forwarding example, `recursive-callback-forwarding`,
compares the wrapper with the original function. Agda checks the map
between both definitions. `mappedBody` uses the target's own recursion
evidence and `mappedQuery` retypes each endpoint and the witness.
`allArguments` relates the two functions at arbitrary related inputs.
For each later kernel substitution, `Mapped.commutes` recovers the same
three encoded values. Replacing two calls to Boolean negation by one
would change the result, as `recursive-callback-contracted` demonstrates.

#### Guarded and recursive returns

The [indexed reader](../../crates/sporec-typeck/src/replay_calls/program/indexed.rs)
checks the family parameters, their explicit universe expressions and
the final callback in the parsed signature, live header and published
definition. In `recursive-dependent-arguments` the result is
`C(i, p, q)` with `p : B(i)` and `q : D(i, p)`. Each family may use every
earlier field. The [operand recorder](../../crates/sporec-typeck/src/replay_calls/program/local/operands.rs)
compares those fields in order, including their binding keys. It reads
the family and earlier field positions from each synthesized type and
checks them against the expected type. Agda checks the resulting sequence
against the same field count used for conversion, recursive calls and
the kernel telescope. Here the field positions must be `[]`, `[0]`, then
`[0, 1]`. A mismatch at `p` ends the trace after the first entry.
A recursive call beyond the visited prefix
has a source position but no recorded arguments. Agda cannot interpret
such a call as a completed return.

A recursive branch can also build the next fields and pass new functions.
In `recursive-dependent-substitution`, the first field becomes
`change(i, p)`. The second now needs type `D(i, change(i, p))`, which
`move(i, p, q)` supplies. Replacing the next `change` and `move` by
projections lets `read` serve as the next callback. Changing just the
fields or just the functions can still leave the return type wrong.

The [spine reader](../../crates/sporec-typeck/src/replay_calls/program/indexed/spine.rs)
reads the written operands by name and the elaborated operands by key.
It checks the leading index of each application before projecting the
remaining expressions. A callback binds its own arguments. In
`recursive-dependent-pullback`, the hidden argument `i => F(n)` and the
callback `i => k(n)` both use the caller's `n` even as the data argument
changes to `x`. Each dependent domain in the group uses the same choice
of index. The [core substitution](../../crates/sporec-typeck/src/core.rs)
renames binders that would capture a free variable in an actual, even
when the caller and callee share a key on recursive entry. In
`recursive-generic-caller-index`, specializing by `n ~= n` before
passing `x` leaves the obligation `n ~= n` in the caller's scope.

`recursive-dependent-mixed-families` passes `B` and `C` by name but
changes the middle family to `(i, a) => D(i, change(i, a))`.
The original `change` still works. The original `k` fails on its third
domain in `recursive-dependent-stale-domain`, even though its result is
still `C(i)`. Agda checks a named operation on the same fresh arguments
as an explicit body. A named family contributes no closure call. An
abstraction such as `i => B(i)` contributes a call to the captured `B`.

The recorder sees each supplied family before the checker compares its
type with the target. It specializes each domain with the earlier values
and rechecks the preceding target after its level variables have been
solved. It then uses the actual families and explicit arguments together
to reconstruct the next domain. A rejected function body has its own
observation in its local scope. A successful call must retain both
argument groups. `Returns.Suffix` checks the same prefix and the return
after substituting the operations.

Four variants of `recursive-dependent-substitution` keep the old
`q`, `move`, `k` or pair `p, q`. The first three stop at positions 1,
3 and 5, counting from zero after the data arguments. In the fourth
variant all six arguments pass. Position 6 compares the result with
the branch target and rejects the call.

In `recursive-dependent-reindex`, the replacement for `D` changes the
prefix needed by the replacement for `C`. Passing the old `q` fails
at position 1. Passing the old family `C` in
`recursive-dependent-stale-family` stops before the first data argument.
`family-at 2` distinguishes this from `operand-at 2`.
The recorded `preparing` site has written syntax but no observed data
arguments. Agda rules out every explicit suffix for that group.

For accepted definitions the reader also compares the completed call
with the published body. Each generated `answer` compares a fully
applied term from head reduction with the expression derived by
following the recorded source sites in Agda.
The general proof in `Invocation` uses the termination argument for each
typed input, independently of the sample calls.

The [return reader](../../crates/sporec-typeck/src/replay_calls/program/indexed/continuation.rs)
keeps the recursive result available while checking subsequent pure
applications. In `recursive-return-chain`, `y` is the recursive result,
`d = prove(n, p, y)` and `e` has type `E(n, p, y, d)`. The final call can
use the expansion of `d`. Switching to `choose(n, p, y)` in
`recursive-return-stale-index` leaves the previously checked `e` at the
wrong index. The reader uses the inferred type even for an unannotated
initializer. It checks the resolved let key, its type and its equation
in the live environment. It then specializes each following domain with
the operands actually seen. `post-at` gives the first failing statement
and the path of argument positions within it. An unused binding still
has to typecheck.

In `recursive-return-direct`, the second argument of `step` must have
type `C(n)`. Passing `1` to the recursive call changes it to `C(1)`.
In `recursive-return-wrong-index`, `Open.refute` checks this leading
index failure at the child. Only disagreements in the later family or
field arguments go through `Suffix.refute` for a continuation.

For an inline child, the recorder sees earlier siblings first. In
`recursive-return-inline` two applications enclose the child. Both
must receive a result at `next(n)`, even though the enclosing branch
returns a value at `first(n)`. The reader pairs the source with the
published body independently, including the exact location of the call.
An inline result has one written occurrence. A let-bound result may be
reused.

A second projection of the checked body preserves the data lets,
matches and guards. At each terminal it pairs a branch number with the
checked call. Reducing the pair to its head selects the branch without
forcing the call. Its actual implicit and explicit arguments specialize
both the declared result type and the next invocation. The checker
reduces the child itself, even if its result will be discarded.
For the original call and each child, the reader rebuilds the target
and the returned term from the positional expressions sent to Agda.
The checker must convert them to the instantiated declaration and the
original call in both directions. A cutoff prevents export.

Agda checks the ordered paths and caller data in `visits`, each child's
specialized indices and returned expression in `children`, and the
original result in `answer`. All three use one `CallTrace.Chain`.
Repeated visits to a branch can have different callbacks and results.
The limit on sample generation can only prevent export. It supplies no
termination evidence.

The [flow projection](../../crates/sporec-typeck/src/termination/flow/replay.rs)
recovers each captured call from the body in lexical order, skipping
parameter annotations. It retains the implicit group behind the explicit
arguments. Agda checks the input and closure columns separately. Direct
references preserve their origins. Computed fields, newly bound functions
and an index saved from the caller supply no data descent.

[Recursive substitution](../../crates/sporec-typeck/src/replay_calls/program/recursion.rs)
renames binders in the written result before substituting all arguments
at once. The reader checks this syntax against the key-based substitution
in the core. Agda independently retypes every actual argument, including
arguments absent from the result. `Reentry` compares the reported index
with the declaration at those arguments. `Iteration` checks the full
matrix from the termination pass. Forwarding a field or a callback
cannot supply strict descent. Induction on the resulting order yields
a finite path to a final application for every related input.

The same completion record handles direct and recursive results.
`Chosen.calls` lists the selected positions, data arguments and captures
for a given caller. Agda derives the list from the return tree, the
machine probes and the recursive transfers. Rust checks even unreachable
rows. A run can skip such a row or visit another row several times.
`Chosen.Along` recovers the local typing and the index equation at each
occurrence. `Chosen.readback` shows that encoding the recovered callers
gives the recorded arguments in order and preserves the initial index.
`Chosen.Later.same-calls` compares any successful run after assigning
machine slots with the original calls under that assignment.

`Checking.Written` takes `accessOpen`, the equality between the three
reconstructed observations and the logs and heads emitted by the checker.
The observation retains the original query and lookup policy.
`Chosen.Replies` instantiates its saved arguments at each typed invocation.
Each step retains the raw index and the one projected through its
family argument. The latter must agree with the initial index after
composition, even when the new data argument selects a different value.

`Chosen.AccessLog.replay` permits a larger evaluation allowance and
any changes outside the requested definitions. It needs the same answers
at all requests, including denials. It preserves the complete open replies.
Conversely, `requires` recovers those answers from the same three logs
under two policies for the same declaration table. This converse does
not apply across implementations. The recorded comparison verdicts
remain separate from the local typing and conversion proofs.

`Chosen.applies` requires the last site to be a direct call.
`Application.After.from-site` identifies its result after any later
kernel substitution. When the only operation is the final callback,
the result uses every field in order and the suffix is unchanged,
the reader also instantiates `Family.WithFields`. This includes calls
without further arguments.
It checks the length of the field telescope against `fieldCount`.
`Suffix.Bind` opens its fields as kernel variables and `Suffix.Supply`
applies typed arguments to the same callback. `Supply.After.same-result`
shows that assigning those arguments to the variables gives the same
result in the dependent target type.

Every accepted indexed replay uses `BranchKernel.Recursive`. The ordinary
forwarding case has the identity substitution. With no recursive call,
the same derivation ends after one site. `AtStep.domains` maps every
well-typed prefix of every family back through the preceding calls.
`same-motive` identifies the two targets when the preceding calls
all forward their results. `same-result` compares resuming the pending
computations with running from the caller. In
`recursive-dependent-captured-fields` an outer field and a fresh
argument can have different values in this very frame.
`recursive-dependent-rebound-fields` checks the distinction inside the
last callback.

`from-source` substitutes the actual inputs into the typing of the
expanded source. Independently, `preserves` derives the result typing at
each recursive call. At any visit, `at-child` types the residual source
at the current target. `ContextAt.body-typed` types the pending source
with a free variable for that result. `from-here` restores the initial
target and `same-source` identifies the resumed value with the entire
expansion in the initial frame. `Kernel.After` interprets both typings
and the identity between the results under further substitution.

The fragment has an ordered sequence of field families over the leading
index and all preceding fields. A result family may use a prefix. Each
family may recompute its arguments using declared pure operations and
fields. The common leading index can follow the data or stay at the
caller's index. Later families can depend on the whole prefix including
the returned value, even when the result family uses only part of it.
[Branching folds](#verify-branching-folds-from-source) extend this case to
several independent requests and matching on their results.

In `recursive-dependent-guarded-reindex` one recursive arm passes new
fields and another also rebuilds the third family. Both use a transparent
helper in another module. `Given.output-index` and `Given.actual` come
from the same selection. Each closed sample compares them with the
index and full application exposed by the original checker, even though
only the first of three fields occurs in the result type.

For a recursive `Id`, `Identity` records both endpoint comparisons at
each site and `Iteration.Equation` propagates the second along the same
execution. The projected query compares the left endpoint with itself
while deriving the shared recursion. The exporter selects
`Result.Chosen` with `OnCaller.observation` from the original query.
Consequently each step of `Chosen.recorded` compares both original
endpoints, including when the data arguments occur in a different order.
A separate source may reuse this endpoint proof via `Family.Via` only
for the same checked program, direct matrix table and two endpoints.
A proof for all inputs still cannot license a blocked `refl`.

#### Verify branching folds from source

To compare one accepted branching fold with its actual checker derivation,
use the matching `spore-spec` checkout and the source path. The file does
not need a catalog entry. Both readers consume the same byte snapshot.

```bash
export SPORE_SPEC="$(cd ../spore-spec && pwd)"
fold="$SPORE_SPEC/spec/conformance/cases/static/accept/recursive-result-binary-tree.sp"
mise run replay:calls --fold "$fold" --keep
mise run replay:calls --fold "$fold" --source-only
mise run replay:calls --source-only
```

The first command checks `SourceFolds.Input.Proof`, the compiler's
`ObservedFold` and their agreement in `ObservedSources.Input`. The
second checks the first proof alone. A compiler rejection or unsupported
projection fails the paired command. There is no automatic fallback.
The last command checks the `recursive-siblings-*` and `recursive-result-*`
sources in both the accept and reject directories without calling Rust.

Pass a regular file you intend to check. The task opens it once and
sends its bytes to the [input bridge](replay_sources.py) on standard input.
The bridge preserves ASCII bytes including CR, LF and tabs. Paired replay
also gives the Rust observer that snapshot. Generated files have fixed
names in a private temporary directory. The bridge creates them exclusively.

Agda reads the text through the end of the file. The proof needs no Rust
syntax tree, expected return value, sample input or termination table. `SourceCertificate`
checks all sites using strict descent on the first input alone. The
allowance of 128 limits conversion search. It puts no bound on the input
size or recursion depth of `Proof.execute`.

The ordinary `mise run replay:calls` additionally checks the projection
from the [compiler](../../crates/sporec-typeck/src/replay_calls/program/indexed/block.rs).

- Each request has a position, a data spine, specialized fields and
  callbacks. The checker supplies local types, branch environments,
  join comparisons and size matrices. Three calls inside one expression
  are three occurrences even if two use identical arguments. One strict
  descent cannot justify another call on the original input.
- In `recursive-result-binary-tree` the two children come from
  `next(true)` and `next(false)`. Both can yield a value in `C(n)`.
  A proof about the left payload cannot be silently reused for the
  right one. Reopening the same result or checking two identical
  applications can identify the payloads. The log retains which
  result was actually matched.
- The data selector, result constructors and selected result arms
  are observed with the checker's own reduction. The observer records
  entries, children, selections and joined values in order. It limits
  fixture generation to 4,096 visits and 64 parent calls. An exhausted
  limit fails the observation. Inputs in skipped rows are still checked
  statically. A failed inference reports its prefix and first fault,
  leaving the rest universally quantified until the text supplies it.
- In `ObservedSources`, `same` checks the query, telescope, return mode
  and full block layout. On acceptance the compiler's matrices justify
  another execution for all inputs in the model. `Agrees` identifies
  its index, answer and complete event log with the source proof.
  On a typing error the reported fault refutes the source judgment.
  `recursive-siblings-no-descent` typechecks locally but refutes
  well-foundedness of the recorded call relation.

The direct reader covers one pure fold over `List[Int]` or the illustrated
binary tree, with explicit families and operations, an optional Boolean
guard parameter and either a family result or a two-case sum with a
single payload. It validates the declarations of supported user-defined
sums. Recursive inputs may use the caller and its data pattern. They
cannot yet consume an earlier recursive answer. Arbitrary type constructor
replacement, mutual recursion, general termination measures and runtime
arrows are outside this reader. An unsupported file or exhausted search
gives no certificate. The result is about the fragment's semantics.
Rust elaboration and reduction are observed on selected programs and
inputs. Code generation and runtime behavior are separate obligations.

#### Unfolding across modules

The [visibility reader](../../crates/sporec-typeck/src/replay_calls/program/visibility.rs)
keeps the original client for every lookup, including a private call
inside a public wrapper. `ClientHead` produces a script of body requests
and committed arms. `Requests.Probe` checks the actual order, permission
answers and outer shapes, including how many arguments are still
pending. In `conversion-hidden-returned-function` the client must keep
all three arguments of `captured(x)(y)(x)`. The observer never forces a
stored field simply to print the enclosing constructor.

In `match-omitted-private-field` the field `ready` is skipped. Writing
`ready: _` requests the hidden body once and still selects the row.
Testing `Bool.True {}` in `match-private-field-reordered` leaves the
whole match pending. A later demand can still discard a suspended call,
save it or test it again. `Recorded.replay` allows the policy to change
anywhere outside the actual requests, including after a denial.
`necessary-answers` recovers the required permission answers from the
same log under any two policies that return genuine bodies.

Each original open observation also has a semantic interpretation.
For any later substitution with a terminating strict run, `ClientSound`
relates the saved head or delayed computation to that run's value.
`Saved.reads` and `Saved.agrees` establish complete, unique readback
for data. `Written.Terms` interprets all three replies at any pair of related
typed inputs, even on a rejected conversion. `Written.Converted` uses a
universal proof to give each triple a common result. The two results
are related at the carrier type and equal at a data type. Turning a
pair of inputs around uses `Relation.converse` on every callback and
tree selector. Each side supplies its own termination derivation.
These facts do not require a terminating strict run on the original
open term.

In `conversion-nullary-opaque`, both endpoints and the witness
stop at the same private `hidden()` under the public `via` wrapper.
`Written.reuse` compares replies from the same projected names and
query across definitions. The left endpoint, right endpoint and
operand must agree after resolving saved variables. All three replies
must survive the change under that same comparison. The new group
supplies typing and descent, including its own call graph. No conversion
premise for the new group is needed.

- `conversion-replaced-private-body` changes the hidden implementation
  and a visible helper the client never requested. `Written.transfer`
  obtains the replies by replaying the original lookup answers.
- `conversion-replaced-public-body` also changes the public wrapper.
  It matches on `select([])` before reaching the private call. The
  proof rules out the old lookup condition and uses `recorded` from
  the newly checked observation instead. The extra requests and branch
  decisions do not affect the three complete replies.

In these two cases unrestricted reduction checks the change from
11 to 17. `ProgramFields.Whole` builds the new kernel `Id` using the
same fields and substitution theorem as for the ordered program.

`conversion-same-private-call` saves the result of `hidden(n)` on one
side. `conversion-replaced-saved-call` moves the binding to the other
side and makes the private function return 17. Both the lookups and the
raw replies change. `HeadSyntax.Aliases` follows each delayed variable
in its own bindings, recursively inside arguments, fields and closures.
`ClientSound.same-value` proves that this preserves the strict result
for any later assignment. Other suspended terms keep their code and
environment. The same transfer now applies with the new call graph.

`conversion-replaced-private-argument` saves `hidden(0)` instead of
`hidden(n)` on the original left side.
All three printed heads and logs agree with their previous versions.
Any allowance retaining the original replies would let `reuse` prove
the new equation, contradicting the checked counterexample.

For `conversion-hidden-argument-erasure`, the two applications
`captured(x)(y)` and `captured(x)(0)` share the printed head and
request log. Both return `x`, but they save different arguments.
`conversion-replaced-hidden-argument` changes the private closure to
return `y`. Its counterexample, together with the transfer theorem,
rules out shared **complete** replies in the first module. The checker
rejects both open proofs. These tests exercise proof transport between
programs without adding a compiler cache.

For a completed demand, `Client.Completed` computes a finite depth.
At this depth or higher the client reproduces the full trace if and
only if every body requested by the demand is available. Unused private
definitions need no permission. A refusal can change the rest of the
trace even when the final answers agree. This bound applies to Agda
replay. Rust can still report an exhausted comparison.

Only a stable pure subject can supply a reusable computation equation.
For example, `match-transparent-recursive-result` exposes `last(xs)`
through a wrapper. The branch can use its tested tag and actual fields.
Unknown fields keep their own projections. Comparing two such projections
must descend into their receivers without reconstructing the same test.
The driver separately checks that a fresh runtime read cannot stand for
a previously saved input. The reducer also keeps argument execution
markers when using an equation.

An index comparison can use the literal assumed by the current branch.
In `conversion-tested-constant-alias` the declaration returns
`C(keep(index(0)))`. The test against `1` licenses `k(1)` in that arm
even though `index(0)` computes to `0`. It cannot license `k(2)` or
justify `k(1)` in the fallback. The former is a local refusal and the
latter has a concrete counterexample.

A consumer choosing another arm must first compute its own subject.
`Image::discriminate` consults the saved test only for a remaining
neutral. A saved `when` premise keeps the original decision.
`Facts.Computed.unchanged` proves the corresponding property of the
strict subject evaluator. Only the separate `index-view` can apply a
literal assumption to an already computed result. `Premise.justify`
obtains that equation from the successful probe or the excluded
Boolean of an earlier unguarded row. Thus in
`conversion-known-condition-consumer` a second test inside `shift`
still sees `0` and computes `5`.

The same typed assignment determines the two endpoint runs and the
witness run in `Arms.For.Client.Probe.AtInput`. Each `Explanation` retains
the demand for that very run. `Progress.Client.cut` finds the unique
return or first denied body along the strict execution. A larger
access policy can resume at that same call with the same arguments and
stack. `Extend.required` shows that completing this run still requires
permission for that call after further substitution and an arbitrary
new continuation. `Opening.ReviewAt.Evidence.AtPair` preserves the
relation on the two typed assignments through all six runs, including
their pending stacks. A strict run may need the argument of a constant
function even when Rust's head reduction discards it.

#### Generic helpers

The [instance reader](../../crates/sporec-typeck/src/replay_calls/program/instances.rs)
uses the checked type arguments, including the ones inferred for
`empty()`. It checks the written binders and explicit arguments before
substitution. In `match-generic-recursive-guard`, the guard calls
`latest[Bool]` and the result calls `latest[Int]`. The reader emits a
single parameterized body. Agda instantiates it twice. Both the installed
body and every link into another body carry the declaration and the
ordered type arguments, even for an unused parameter. The graph still
comes from the original declarations. Agda checks typing and descent
for the resulting table.

This step covers finite ground instances of pure helpers with small
type parameters. It rejects an uninstantiated helper and a recursive
edge that would require a new instance of an active declaration.
The compiler still supplies the implicit solutions and nominal types.

### Dependent fields and motives

The task also checks `ObservedEliminations.agda`. Its four modules
cover products, alternatives, Boolean tags and tags with payloads. Each
proof has the name of its `eliminate-*` case from
[`dependent.rs`](../../crates/sporec-typeck/src/replay_calls/program/dependent.rs).
The index checks that the closed examples in Spore Spec use the very
same definitions. It also compares the full visit sequence for the
reversed tuple call, including its captures and argument order.
For example, a successful test of `p.tag` can change the type of the next
field `p.value : F(p.tag)`. A binding can precede the test. A test of a
literal in that field must already know the specialized type. A new
runtime read cannot reuse a fact about an earlier saved value.

The test reader uses two inputs from the same source.

- The declaration gives the field order, each dependency on the previous
  fields, the callback signature and the result family. The body gives
  the order of tests and captures. Omitted fields keep their projections.
- A test-only observer sees each checked operand and the branch result
  immediately before `expect`. It reads the ordered local slots, constructor
  equations and the inferred and expected types, and compares them in
  the live branch environment. A failed visit must end at the reported
  diagnostic span. Repeated visits must agree.

Agda runs the existing program machine up to the selected application.
`Compare.replay` rebuilds the report from this site alone, including the
number and types of captured locals. `Audit.certify` checks the complete
report and the remaining caller environment. This comparison is equivalent
to checking the path, subject, field types, bindings, visits and decision
individually. At most one report can agree with a given site, including
when the call fails. The call solver independently derives or refutes
the typing judgment. A successful definition also needs a
certificate covering all constructor inputs and every result site.
The certificate takes its rows directly from the matched observations.
For readable field data, the same assignment specializes the source
subject, the arguments and the result of the dependent call. A
failed search, unknown comparison or unsupported projection fails the
export. None of these is evidence of a negative conversion.

The result expression is checked as a dependent call. Agda constructs
the kernel arguments for the subject and its projections. It checks the
application against the source positions, reduces the family and proves
that the branch result still has the written type after substitution.
For an identity result both endpoints retain their own positions.
The result family can take the entire telescope without the record
(`eliminate-record-values`). Parameters classified by the subject can
also read fewer fields or read one twice (`eliminate-record-order`).
Both positive and negative cases use the same trace comparison.

When the result family takes projections alone, the reader also exports
the Pi domains from the checker's local context before application.
For example, `eliminate-record-prefix-repeat` and `eliminate-record-rebind`
both return `C(p.T, p.y, p.T, p.x, p.y)`. The last two values are
classified by the first type parameter in one declaration and the
second in the other. Applying the family hides that difference.
`Compare.Applied` compares the two readings of the declaration and
specializes it at the selected positions. `Read.Declared` requires the
same signature for the kernel context receiving those arguments.
Each step names its substitution so later projections can reuse it.

In `eliminate-tuple-inverse`, the body calls `k(y, x)`. The result
family of `k` exchanges its independent inputs back to recover `C(p)`.
In `eliminate-tuple-motive-inverse`, the required type also reads both
projections. The callback must return `C((y, x), y, x)`. Returning
`C((y, x), x, y)` passes both argument checks and rebuilds the original
tuple, then fails the result comparison.

In `eliminate-case-projections`, the type and value functions
test the constructors in opposite orders. The observer visits both
definitions. Each use of the type function is tied to the selection made
when checking its own body. For a Boolean first field, the next domain
is obtained from the family clauses before checking the actual field.
Changing only the returned value or the index in the family changes the
proof obligation even if all the local spellings stay the same.

The checker also sees any trailing static assertions. They do not
contribute extra match arms. For example, `eliminate-tuple-inverse`
instantiates its function at `(true, false)` with a callback that returns
its second argument. Both the Spore assertion and the closed machine
calculation in `Order.Concrete` yield `true`.

In `eliminate-tuple-inferred`, the first component determines the
implicit parameter. The next component is a type, followed by a value
of that type and a proof about the value. The checker uses the saved
components in declaration order once it has solved the parameter.
`Examples.Inferred` supplies the solution and the four inputs explicitly.
It checks that the kernel returns `false` and that the machine produces
its encoding. The replay compares the source query and field telescope.
The final call, the wrong proof and the two runtime reads in
`eliminate-tuple-reread` are checked independently by Spore.

In `eliminate-case-tag-family`, the first field can be
`From { T, sample }`. This determines the type of the next field,
`value : T`. The observer reads a field such as `p.kind.sample` only at
the tested receiver. All three arguments of `take(T, value, sample)`
pass their domain checks. The result fails because the full input used
by the callback has changed. In `eliminate-case-tag-value`, the type
comes from the tag and the value comes from the enclosing record.
The two matches share their input and use different row orders.

Kernel elimination is parametric in the well-formed motive. The source
projection covers explicit applications, projections, selected tuple
and record matches, binary alternatives and Boolean tests. A tested
first field may determine one later field through a transparent family
selecting a constant or a small type in a constructor payload. It assumes
the interpretation of external parameters and the behavior of callbacks
on related inputs. The recursive program reader above handles nested
guards and dependent arguments on one computed index. Destructuring
arbitrary dependent fields inside those guards remains open. Neither
reader certifies the parser, name resolution or all Rust executions.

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
