# What is verified?

In [grow.sp](../examples/grow.sp), `grow` and `grows_by_one` are both Spore functions. The second function’s return type states a property of the first. Its body is the proof. `spore check` type-checks both functions directly, without translating them to Agda or calling an external proof assistant.

Two separate questions concern the language itself:

- **Do the rules have the intended properties?** The [Agda proofs](https://github.com/spore-lang/spore-spec/tree/main/proofs) cover formal models, such as the pure core and task cancellation.
- **Does the implementation follow the rules?** Conformance tests compare observed behavior with the [language specification](https://github.com/spore-lang/spore-spec). Replaying selected observations in Agda checks those cases, not the Rust compiler or runtime for all inputs.

For a [restricted family of recursive folds](../tools/conformance/README.md#verify-branching-folds-from-source), Agda can also read a source file independently and prove typing and evaluation for all inputs of the model. The paired replay compares this proof with one reconstructed from the checker. It leaves general front-end correctness, code generation and runtime behavior open.

## What if the specification is wrong?

In a copy of [grow.sp](../examples/grow.sp), change `grow` to return `n + 2`. The proof of `grow(n) ~= n + 1` fails. Now replace the proof function with this one:

```spore
fn grows_by_one(n: Int) -> (grow(n) ~= grow(n)) { refl(grow(n)) }
```

The check succeeds and `main` returns `43`. Despite its name, the new function proves only that the result equals itself. The compiler cannot tell that you meant “add one”.

When delegating an implementation, fix the signature and the property first. Keep the original [HoleReport ID](hole-report.md) and use `spore check-fill` to verify a single expression against that snapshot. Inspect the edit and recheck the saved project. An explicit `@{}` is an outstanding obligation, not an assumption. Both `check` and `run` reject it.

## Cancellation and cleanup

`task { ... }` and `await` build a pure task description. Only `task.run` drives it. `Task.all` starts children in input order and collects results in that order, even if replies arrive in reverse. `Task.race` waits for the loser to stop and release its resources before continuing. Neither operation detaches a child. There is no general `spawn`, `parallel_scope`, channel or `select` API. The `~>` arrow permits runtime work; it does not specify a time budget or a list of effects.

[The cancellation experiment](../examples/README.md#cancel-an-acquisition) illustrates three different kinds of evidence:

- **Execution.** The example exercises two replies from a simulated driver. The [executor tests](../crates/sporec-driver/tests/language/task.rs) also cover cancellation during use and completions that arrive during cleanup.
- **Model.** In the [Agda cancellation model](https://github.com/spore-lang/spore-spec/blob/main/proofs/Task/Cancellation.agda), `zero-leaks` pairs successful acquisitions with cleanups in executions that finish with no outstanding scopes. If cancellation comes too late, `AlreadyCompleted` carries the resource that still needs releasing.
- **Host contract.** The [driver](../examples/platform/README.md#implement-a-driver) must report the real outcome and complete cleanup requests. If it reports `Cancelled` after actually opening a resource, the executor has no handle to release. Forced process termination falls outside this model.

Two [nested executor tests](../crates/sporec-driver/tests/platform/executor.rs) replay fixed replies with immediate callbacks, blocking waits and stepwise resumption:

- A losing `All` group has one buffered result and one acquisition. If cancellation succeeds, the executor skips the inner release. If the acquisition has already completed, it releases the resource exactly once, without using it. The outer release finishes before the parent submits its next request.
- Both replies to a nested race arrive during a sibling’s cleanup. The first buffered reply wins after cleanup. Reversing their arrival reverses the winner, not the order of the `All` results.

Run `cargo test --locked -p sporec-driver --test platform executor::` to compare the event traces. The [Agda proofs](https://github.com/spore-lang/spore-spec/tree/main/proofs) establish properties of the models. They do not prove that the Rust executor follows those models for every nested race and task schedule.

## Reproduce the checks

The [specification suite](https://github.com/spore-lang/spore-spec/tree/main/spec/conformance) supplies the expected results. The Rust observer receives the program and the names to inspect, not the answers. One case can make several claims. The rule labels `checked` and `documented` describe the specification's coverage, not an implementation's pass rate.

A snapshot with [Spore `8dacb62`](https://github.com/spore-lang/spore/commit/8dacb62b0297a3c56850cdf0156751b7908bbd49) and [spore-spec `b97bacc`](https://github.com/spore-lang/spore-spec/commit/b97bacc2b00a6a62ebbb60e9da4d669ab3d72fee):

| Check | Result | Scope |
| --- | --- | --- |
| [Rust observer](../tools/conformance/README.md#run-the-conformance-suite) | 2,311 claims passed across 1,228 cases | 1,228 syntax, 837 static, 244 dynamic and 2 contract claims |
| [Agda replay](../tools/conformance/README.md#run-agda-observation-replay) | 117 observations verified | Selected outputs and traces from the implementation, not all inputs |

Use the linked runner instructions with those two revisions to repeat the snapshot. To check the models independently, run `mise run test:proofs` in `spore-spec`.
