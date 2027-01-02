# `spore-cabi`

C11 host SDK for embedding Spore platform applications from C, C++, or any language supporting the C ABI.

## Design boundary

`spore-cabi` exposes Spore's closed platform boundary without leaking internal VM `Value` layouts or reference-count headers across FFI:

- **Explicit host context (`SporeOps`)**: each `SporeInstance` receives its own `env` pointer and destructor instead of relying on global linker symbols, enabling multiple isolated instances in a single process.
- **Closed data channel (`SporeValue`, `SporeAbiType`)**: supports `Unit`, `Bool`, arbitrary-precision `Int`, IEEE-754 `numeric.F64` (`Float`), UTF-8 `Str` (with explicit length), `List[Str]`, length-delimited `List[Byte]`, `HostHandle`, `Option[A]`, and `HandleResult[A]`.
- **Generational host leases (`SporeResourceTable`)**: issues opaque `SporeHandle` tokens, validates ownership and slot generations under `acquire`, tracks active slot counts (`spore_resources_len`), supports immediate lease-free closing (`spore_resources_try_close`), and drains active `SporeLease` guards (`spore_resources_begin_close` / `spore_resources_finish_close`) before retiring or reusing a closed slot.
- **Event-driven suspension (`SporeWake`)**: host operations may return `SPORE_POLL_PENDING` and retain a cloned `SporeWake *` (identified via `spore_wake_id`) to resume the instance later via `spore_instance_resume`, or drive synchronous workloads directly via `spore_instance_call_sync`. Hosts whose FFI callbacks cannot return structs by value (such as Python `ctypes`, Bun/Deno FFI, or Ruby `Fiddle`) can register operations via `spore_bindings_add_operation_out` (`SporeOperationOutFn`), which writes into `SporePollResult *out_result`.
- **Typed C glue generation (`spore_checked_emit_c_header`)**: generates a `<Prefix>HostOps` struct, `<prefix>_register_bindings`, `<prefix>_expected_origin`, and typed `<prefix>_start_<export>` entry helpers from a checked platform's monomorphic `pub extern fn` operations and exports.

## Build and link

### Declarative `spore.toml` + `spore build`

Declare `[platform.c-abi]` in the platform's `spore.toml`. Any application targeting that platform automatically inherits C ABI output on `spore build` (unless the application explicitly opts out with `[build] target = "executable"`):

```toml
# In a platform's spore.toml:
[platform.c-abi]
prefix = "memory"

# In an application's spore.toml:
# `[build]` is optional when the selected platform declares `[platform.c-abi]`.
# Add `[build] target = "c-abi"` only if the platform omits `[platform.c-abi]`.
#
# Optional overrides (all fields optional; omitted settings use defaults):
[build.c-abi]
out-dir = "target/cabi"
prefix = "memory"
header = "memory_host.h"
sdk-header = true
pkg-config = true
```

Run `spore build` in either the application or a standalone `type = "platform"` directory to generate:

- `target/cabi/spore.h` (matching the active toolchain version)
- `target/cabi/<prefix>_host.h` (`<Prefix>HostOps` and `<prefix>_register_bindings` with a compile-time ABI version check)
- `target/cabi/spore-cabi.pc` (`pkg-config` file pointing to `libspore_cabi`)
- `target/cabi/cabi-manifest.json` (machine-readable inventory of generated artifacts, operations, and exports)

Pass `-o <dir>` to redirect the artifact directory cleanly during external builds.

### Linking manually

```sh
cargo build --release --locked -p spore-cabi
```

Link your host against `libspore_cabi` and include [`crates/spore-cabi/include/spore.h`](include/spore.h):

```sh
cc -std=c11 -Icrates/spore-cabi/include host.c -Ltarget/release -Wl,-rpath,"$(pwd)/target/release" -lspore_cabi -o host
```

For static `*-unknown-linux-musl` hosts linked with `musl-gcc`, pass Rust's `self-contained/libunwind.a` right after `libspore_cabi.a` so the linker does not pull glibc `libgcc_eh.a` (`_dl_find_object`).

## Ownership and thread safety

- `SporeBindings`, `SporeProgram`, and every `SporeInstance` instantiated from the same `SporeProgram` share non-atomic `Rc` state (`!Send + !Sync`) and must stay on a single OS thread or under one external synchronization domain covering the `SporeProgram` and all derived instances.
- `spore_instance_start`, `spore_instance_call_sync`, `spore_instance_resume`, and `spore_instance_close` are non-reentrant: re-entering the same `SporeInstance` from inside a host operation callback returns `SPORE_ERR_INVALID_ARG`.
- `spore_bindings_add_operation` / `_out` immediately assume ownership of `op_ctx` / `drop_op_ctx`, and `spore_program_instantiate` assumes ownership of `ops->env` / `ops->drop_env` whenever `ops` is non-NULL, invoking the destructor even on argument, link, or runtime errors.
- `SporeWake` is `Send + Sync` (safe to clone, inspect with `spore_wake_id`, store, and wake from worker threads before handing back to the thread driving `spore_instance_resume`).
- `SporeInstance` internally retains an `Rc` reference to its `SporeProgram`, so callers may free `SporeProgram` either before or after freeing `SporeInstance` on the owning thread.
- `spore_checked_link` unconditionally takes ownership of `*checked_slot` and `*bindings_slot` and sets both pointers to `NULL`.
