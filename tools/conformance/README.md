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

## Replay dependent expression trees

Use a trusted local `spore-spec` checkout with `Cartesian.ExpressionAudit`,
`Cartesian.RecursiveKernel`, `Cartesian.ProgramKernel`, `Cartesian.ProgramMotive`
and the corresponding conformance cases. This opt-in task is independent
of the pinned catalog. It checks the generated modules with Agda in safe
mode, then removes its temporary directory.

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

The same task imports `ObservedPrograms.agda` from `ObservedCalls.agda`.
Its [program reader](../../crates/sporec-typeck/src/replay_calls/program.rs)
pairs parsed declarations with elaborated definitions. It checks nominal
names before encoding sums of products, matches binder positions against
fresh keys and retains written list specializations on patterns. The
projection accepts ordinary pure functions with one nonempty group of
explicit parameters. Direct calls keep their argument lists in source
order. Agda relates the whole call to successive unary applications.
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

The reader observes selected rows in head reduction after all guards
succeed, reads the demanded data and runs `Checker::compare` in both
directions on each of the three pairs. An exhausted comparison fails
the replay. A callback may ignore an argument, so the strict proof machine
can visit more branches. Agda derives a demand evaluation from that run
and checks the observed rows against the demand evaluation. An explicit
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

For a caller matching on its inputs to prove an `Id`, the reader keeps
each pattern and guard and removes just the outer `refl` at each leaf.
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
in the open branch environment. Two calls convert precisely when their
machine traces can meet. At a suspended pattern or guard, this requires
the entire stopped states to agree, including their continuations.
In `match-suspended-fallback`, all three occurrences of `single(xs)`
wait for the same list. Replacing the witness argument with `single(ys)`
changes the state. For `xs = []` and `ys = [1]` the endpoints give 9 and
the witness gives 1. Agda computes both decisions before comparing
them with the recorded booleans.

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
all four leaves. Both open and symbolic proofs are required to construct
the kernel term.

For a wrong witness the reader also checks the three expressions again
in copies of the original telescope. It exposes the indicated arm even
if an earlier arm shadows it. Four concrete inputs
exercise the Rust reducer. For example, the probe lists are prefixes of
`[0, 1, 2]`, so a witness using the constant `1` for the second element
would pass those probes. Agda independently searches for a typed
counterexample and exposes it as `rejectedInput`. For accepted branches
it checks an exhaustive symbolic partition. The remaining tail can have
any length. `Family.Ordered.proof` inhabits the kernel `Id` between the
two separately computed fields. `Family.Ordered.Natural.commutes` relates
all three fields to source executions after kernel substitution.

The generated `sites` declaration requires a kernel `Id` at each position in
`Open.leaves`. Each binding extends the local telescope at its head.
The witness uses all local slots. Both endpoints use the original
arguments recovered from the tail of that same typed assignment.
`Family.AtSite.sample` checks closed data with the same environment
checker used in counterexample search. Higher-order values can supply
their logical relation directly through `Family.AtSite.instantiate`.
`Family.AtSite.agrees-with` relates the local result after substitution
to the whole witness and every exposed arm at that caller.

The separate `instances` declaration requires one typed local assignment
at every such position. Agda fills the refined input slots from the
same representatives used in counterexample search, then checks the
complete local telescope. An instance rules out an empty domain for
the local theorem. It does not imply that an earlier row lets execution
reach this position. The kernel proof never uses the chosen sample.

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

This recursive projection covers data identity motives. Explicit
termination measures and runtime arrows remain outside it.

### Dependent fields and motives

The same task imports `ObservedEliminations.agda`. Its four modules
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
on related inputs. Combining arbitrary nested dependent guards with the
recursive program projection is still open. Neither reader certifies
the parser, name resolution or all Rust executions.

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
