# Run a Spore project in a Web Worker

This development target packages a checked `basic-cli` project and its
runtime into one WebAssembly module with no imports. It reuses the native
compiler's closure conversion, layout and runtime services. A small dispatcher
executes the lowered calls and branches. Type checking happens at build time.
The regular `spore build` path still produces native machine code.

## Build and test

Run from the root of a trusted Spore checkout on Unix. Use Rust 1.95 with
the `wasm32-unknown-unknown` standard library. The first two commands fetch
the example projects' locked dependencies. The packer runs Cargo offline
in the compiler checkout to embed each project in its own temporary build.
Use fresh output paths.

```sh
cargo run --locked -p spore -- fetch --locked examples/semver
cargo run --locked -p spore -- fetch --locked examples/utf8check
mkdir -p .artifacts/web
cargo run --release --locked -p spore --example build-web -- examples/semver .artifacts/web/versions.wasm
cargo run --release --locked -p spore --example build-web -- examples/utf8check .artifacts/web/utf8.wasm
node examples/web/check.mjs
```

The [smoke test](check.mjs) exercises both existing projects, including
pattern matching, byte input across a chunk boundary, failure exit codes,
a denied file access and successful calls after errors.

## Call a module

Serve [runner.mjs](runner.mjs) and the built module beside a module Worker.
In that Worker, compile once and reuse the returned function.

```js
import {createRunner} from "./runner.mjs";

const bytes = await (await fetch("./versions.wasm")).arrayBuffer();
const run = await createRunner(bytes);
const {code, stdout, stderr} = await run(["compare", "1.0.0-rc.2", "1.0.0"]);
postMessage({code, stdout, stderr});
```

`run(argv, stdin)` takes an array of strings and an optional `Uint8Array`.
The program sees `spore-app` as its first argument. Both output streams are
independent byte arrays, safe to keep after the next invocation. Each call
starts a new VM with fresh handles and input. A nonzero program exit still
returns both streams. A trap rejects the promise and discards the instance.

Only argument access, standard input through `-`, and stream writes are
available. File paths, process execution, timers and terminal requests fail.
The adapter allows 4,096 arguments without embedded NULs, 16 MiB of combined
argument and input bytes, and 64 MiB of program writes per output stream.
These limits do not bound execution time, stack use or other allocations.
Calls run synchronously inside the Worker. A caller that needs cancellation
can terminate the Worker.
