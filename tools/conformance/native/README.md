# Source-to-executable replay

Run this from the compiler repository on an Apple Silicon Mac. Use a trusted
checkout of [spore-spec at d47dcdf](https://github.com/spore-lang/spore-spec/commit/d47dcdf3db080a043be5ab5a760e0ab09bed09ff).
It contains the source reader and recursive programs from
[spec PR 122](https://github.com/spore-lang/spore-spec/pull/122).
This opt-in replay leaves the conformance suite's release pin unchanged.

```bash
SPORE_SPEC=/path/to/spore-spec mise run replay:native --keep
```

Each positive case produces the complete `main.sp`, its signed `app` and the checked Agda
modules in a private directory under `.artifacts/`. Omit `--keep` to discard
them. The runner disables the Spore cache. It uses Agda 2.9.0 in safe mode
without K and discards any interfaces from the spec checkout.

## What the theorem says

The two calls in [the direct fold](https://github.com/spore-lang/spore-spec/blob/d47dcdf3db080a043be5ab5a760e0ab09bed09ff/spec/conformance/cases/static/accept/recursive-siblings-dependent.sp)
descend on the same tail. Only the second swaps the two callbacks. For a
single item, index 5 and seed 2, their answers are 7 and 3. The caller computes
`b = 2 + 7`, builds `Gap[9, 3]` with value 6 and a proof of `6 ~= 9 - 3`, then
returns 15. The runtime keeps the value and erases the equality. Passing the
swapped callbacks twice would give 7 and still typecheck.

| Entry | What changes at a recursive call | Closed output |
| --- | --- | --- |
| [Direct](Direct.agda) | The second call swaps callbacks. The caller combines the two results with a dependent witness and a tail call. | `31` |
| [Guarded](Guarded.agda) | A match on the first result can skip the second call. | `31` for true, `0` for false |
| [Mixed](Mixed.agda) | The left call changes the index, field, motive and six callbacks. The right call keeps the original arguments. | `6` at index `7` |

In [the mixed fold](https://github.com/spore-lang/spore-spec/blob/d47dcdf3db080a043be5ab5a760e0ab09bed09ff/spec/conformance/cases/static/accept/recursive-result-mixed-indices.sp),
the outer call has `n = 5`, `p = 2` and `change(i,a) = a + i`. The left
call takes the head `8` as its index and `7` as its field, while its result
family is fixed at the **old** index and field. Its payload must be lifted
from `Indexed[2]` to `Indexed[7]` before the two results can be combined.
[IndexedCode.derive](IndexedCode.agda) checks the new closures with their
actual captured operands. `Mixed.anchor` recovers the equality between the
stored anchor and the requested index. Only the payload is printed.

For each **fixed compiled function**, `Simulation.preserves` relates the
answer read from the checker proof to execution from the corresponding native
frame for every input list, index and valid interpretation of the families
and callbacks. Its premises specify how values are represented and what each supplied
closure does at its arguments. The closed `end-to-end` declarations discharge
those obligations on the actual callback code and prove [Certified](Delivery.agda)
for the particular main program. They require the interpreter and the process
output to agree with that source answer. Neither observation is an input to
the induction.

### A false positive for output comparison

The runner also builds two programs with seed zero. One uses the direct
fold. In the other, both calls pass the callbacks in swapped order. Both programs typecheck, both interpreters return `5` and both
executables print `5`. [Counterexample.reject](Counterexample.agda) proves
that the second artifact cannot implement the original fold contract. On
the one-item input above, its compiled function returns `7`. The contract
would force `15`, contradicting determinism. This is a checked refutation,
so a tool failure cannot count as a successful negative test.

## Following a certificate

1. The [reader](../replay_sources.py) takes one snapshot of the declaration.
   [The checker](../../../crates/sporec-typeck/src/replay_calls/program.rs)
   verifies that its parsed items start the full module and collects its
   evidence while checking that entire module. `CheckedApplication` binds the
   prefix and the whole file to the two observations. `ObservedSources` identifies
   the parsed problem, signature, mode and layout with the checker projection.
   [SourceAgreement](SourceAgreement.agda) applies the spec's open-term
   theorem, including the equality of the two event histories.
2. [The observer](../../../crates/sporec-driver/src/build/replay.rs) builds
   through the managed driver and reads back the published file through
   [the runtime loader](../../../crates/spore-rt/src/aot/text.rs). It compares
   the entire file with an independent uncached link from the checked image
   used by the interpreter. This comparison includes the prelinked runtime,
   padding and signature. It emits service indices from the Rust `Api` enum.
3. [ManagedImage](ManagedImage.agda) checks the header, little-endian words,
   function boundaries, slot counts and postcard bytes. [ManagedArm](ManagedArm.agda)
   executes the supported AArch64 instructions symbolically, tracking frame and
   table pointers, stack saves, volatile registers, service responses and
   forward branches. This follows the [Arm calling convention](https://github.com/ARM-software/abi-aa/blob/main/aapcs64/aapcs64.rst)
   and [Apple register rules](https://developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms).
4. [ManagedRuntime](ManagedRuntime.agda) interprets the selected
   [frame services](../../../crates/spore-rt/src/aot.rs). A child return must
   come from executing the function at its actual id with its captures and
   arguments. [ManagedCache](ManagedCache.agda) relates this semantics to
   execution with the closed-global cache, starting empty. The final
   result is unique. There is no successful derivation for a stuck machine.

## Trust boundary

This is per-artifact translation validation. The formal semantics cover these
source shapes, the [printed caller grammar](Client.agda), the instructions exercised on
successful paths, and the pure service subset they need. An unsupported
instruction on a required path, a missing field on a required success path,
or an unresolved call prevents the proof.

The general Spore parser and elaborator remain trusted. The spec reader
checks the recursive declaration. The caller is restricted to an exact
rendering whose arithmetic also supplies the instantiation of the source
proof. The trusted boundary includes getting the actual bytes and observations
into Agda, the loader and signature checks, the correspondence of the instruction
model with the processor, and the Rust implementations of services, integer
arithmetic, storage and output. Execution assumes sufficient resources.
There is no whole-compiler theorem, verification of the prelinked runtime's
own machine code, or coverage claim for other architectures, platform effects
or the separate scalar backend.
