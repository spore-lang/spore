# Platform projects and event loops

Run the console project from the repository root.

```sh
cargo run --locked -p spore -- check examples/platform/spore.toml
cargo run --locked -p spore -- run examples/platform/spore.toml -- "hello"
```

The [application](src/main.sp) imports `cli` and defines a private
`main(args: List[Str]) ~> cli.Exit`. It prints its one user argument
without adding a newline. The first item in the argument list is the
application package name. An output failure returns status 1. Missing,
extra or non-UTF-8 arguments return status 2. Arguments following `--`
belong to the application, including option-looking strings.

The console target owns stdout and the process result. The launcher
checks that the result is in 0 through 255. `spore check` accepts
`--json`. Running a manifest rejects both `--json` and
`--allow-file-read`. The standalone file mode still offers the explicit
Unix `os.FileRead` capability.

## Select and connect a platform

1. The [application manifest](spore.toml) names one direct platform
   dependency and selects an entry file and binding. An entry may also
   be a record of callbacks. Every package supplies its name, version
   and type. The prototype reads local path dependencies and flat
   `src/*.sp` modules. Local module names are ASCII identifiers.
2. The [platform manifest](console/spore.toml) selects a target, the
   contract module and adapter, the private host module and the public
   modules in `exposes`. A second platform or conflicting source for one
   package is an error. Target names identify in-process host protocols.
   These keys and the native representation are experimental.
3. The checker resolves each import in its package. Only whole-module
   imports such as `import cli;` are available. The [public API](console/src/cli.sp)
   can import [native](console/src/native.sp). An application cannot
   import that module or reach it through `cli.native`. A same-named
   application file has its own identity and requires its own bodies.
4. The checker validates the selected binding as an argument to
   [connect](console/src/bridge.sp), using ordinary type conversion.
   The host provides implementations of the private module's declarations
   and specifies the public export fields it expects. Source identity,
   target, module, operation names, argument and result types, purity
   and both sets of names must agree before execution.
5. Each instance owns its host state and interpreter. Instantiation runs
   the pure adapter once. Its closures can call runtime operations later.
   In the console project, only the exported `run` reads argv, invokes
   the application and translates its exit value.

An ordinary library sees its own modules and those of its direct library
dependencies. A platform-specific library declares the same
`[project].platform` and direct platform dependency. The application
also has to list that library in `[project].platform-packages`.
A library can always be given a narrower callback explicitly. A visible
operation can still be denied by the instance or fail at the device.

## Supply an event-driven host

```sh
cargo run --locked -p sporec-driver --example platform_events -- 1 2 3
```

The [Rust host](../../crates/sporec-driver/examples/platform_events.rs)
starts two instances of the [same application](../events/src/inbox.sp).
They share an event queue. Each has its own output buffer. The result is
`[["1","3"],["2"]]`. The [platform](../events/mailbox/src/messages.sp)
builds a single-request `task.Driver` from its own [queue operations](../events/mailbox/src/queue.sp).
Posting commits the message before the acknowledgement is consumed.
Both instances can suspend before the host starts draining the queue.

- Use [`Checked::load`](../../crates/sporec-driver/src/platform/mod.rs)
  to read a snapshot. Supply the expected canonical platform path,
  package, version, module and target in `Origin`. Register typed Rust
  callbacks and exports in `Bindings`, then call `link`. A manifest
  never loads arbitrary native code. The built-in launcher offers the
  console provider to a selected source using `spore-console-v1` and
  `native`. Other targets use the Rust embedding API.
- The external interface supports `Unit`, `Bool`, arbitrary-precision
  `Int`, `Str` and `List[Str]`. Hosted declarations are monomorphic
  `pub fn` runtime signatures without bodies. A concrete export record
  exposes public callable fields. Spore callbacks, records and proofs
  stay on the Spore side. A checked signature cannot guarantee that a
  host wrote the promised bytes or observed its cancellation contract.
- An [instance](../../crates/sporec-codegen/src/platform.rs)
  accepts one active export call at a time. `start` runs until return or
  a pending operation. A callback can return `Poll::Ready` or save its
  `Wake`, queue the event and return `Poll::Pending`. Call `resume` with
  that wake and a typed reply. A stale, foreign or mistyped event leaves
  the pending call intact. `run` drives the same steps using a wait
  function. If waiting fails, use `pending_wake` to resume the same
  invocation. Temporary `Ref` cells live across suspensions until the
  export returns. Host state lives across invocations. Keep the instance
  alive until the export returns, then call `close`.
  Dropping a suspended interpreter abandons that execution.
- The shared task executor retains the continuation, active requests,
  queued completions and cleanup obligations while a driver call is
  pending. It cannot close a waiting instance. The host is responsible
  for eventually answering, including confirming actual cancellation.
  A wake identifies one host call. A driver's reuse of a public ticket
  for an identical request still requires a separate freshness contract.

The [contract tests](../../crates/sporec-driver/tests/platform/contract.rs)
cover package access, application records and link failures. The
[executor tests](../../crates/sporec-driver/tests/platform/executor.rs)
compare immediate replies, blocking waits and callback-driven execution
at every operation, including cancellation and nested release.
