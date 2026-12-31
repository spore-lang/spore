# Bind a Spore provider to a platform

Run these commands from this directory with a checkout build of `spore`.
The project has no registry dependencies.

```sh
spore check app
spore audit app
spore check app --host host.toml
spore audit app --host host.toml --json
spore run app --host host.toml --interpret
spore run app --host host.toml
spore build app --host host.toml --output hello
./hello
```

Both runs and the standalone executable print `Hi, 孢子!` followed by a newline.
The binary contains the provider. It does not read the profile at launch.

## Follow one write

1. The [application](app/src/main.sp) imports [cli](platform/src/cli.sp).
   The [pure adapter](platform/src/bridge.sp) attaches the application to
   the exported `run` callback. Calling it starts the program.
2. The [platform](platform/spore.toml) selects one private [host module](platform/src/native.sp).
   Its declaration `pub extern fn write(text: Str) ~> Bool;` has no body.
   A monomorphic runtime signature without `extern` at the same location
   is accepted as an implicit external for compatibility.
3. The launcher's [profile](host.toml) selects the exact platform directory
   and target, a Spore source file and a pure factory. Paths are relative to
   the profile. Pass it explicitly and review both the profile and source.
   A manifest cannot select a profile. The driver checks the original project
   before deriving the private `ports.Provider` record from the checked ABI.
   Each operation becomes a field with its runtime function type.
4. The [provider](provider.sp) imports that type and constructs the record.
   It can use the standard library. It cannot import the app, platform or
   underlying host module. The driver checks the combined graph, including
   all fields, even ones unused by this entry. There is no runtime name lookup
   of arbitrary symbols.
5. The factory captures a single output callback. Spore encodes UTF-8 and
   advances by the number of bytes accepted. Empty input succeeds immediately.
   Zero progress, failure or excess length returns false. A prefix may already
   have been written. The application chooses the process exit code.

This first CLI profile supports a single provider source, an export
`run: () ~> Int`, and the input `out.write_some = "stdout.write_some"`.
The callback receives immutable bytes and a byte offset. The built-in Rust
operation checks the range, writes to stdout, flushes and returns a byte count
or a negative result. The same operation serves both backends. The profile
cannot request process, file or terminal access. For other host protocols,
see the [embedding API](../platform/README.md).

## Read the audit

`spore audit PATH` checks a source file, script or project without invoking
the application, provider or host. Without the profile this example has one
unresolved external. With it the audit lists one external, its provider field
and one underlying stdout operation. An unresolved binding can be inspected
but prevents execution. Add `--json` for per-declaration details.

Both this provider and the built-in console report `stdout.write` when their
output operation is reachable at runtime. If a selected launcher's ABI does
not match the checked project, the audit fails without claiming any bindings.
The JSON error retains `status` and `message` and includes the unbound
inventory under `audit`.

- Declaration counts include unused axioms and explicit and implicit externals
  throughout the resolved graph. The audit reports source locations and
  signatures. Local declarations retain distinct identities.
- `logical` follows typed dependencies, including signatures and erased terms.
  `runtime` uses the backends' demand analysis starting from the application
  connection or the selected standalone entry. Both are conservative.
  The reachable column uses logical reachability for axioms and runtime
  reachability for operations. Missing entry information yields `null` in JSON.
- A path witnesses a typed dependency. A callback can be supplied and never
  called. The audit does not predict a particular run or certify host behavior.
  Built-in primitives referenced by the entry are listed separately.
