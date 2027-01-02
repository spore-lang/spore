# `spore-cabi`

C11 host SDK for embedding Spore platform applications from C, C++, or any language supporting the C ABI.

## Design boundary

`spore-cabi` exposes Spore's closed platform boundary without leaking internal VM `Value` layouts or reference-count headers across FFI:

- **Explicit host context (`SporeOps`)**: each `SporeInstance` receives its own `env` pointer and destructor instead of relying on global linker symbols, enabling multiple isolated instances in a single process.
- **Closed data channel (`SporeValue`, `SporeAbiType`)**: supports `Unit`, `Bool`, arbitrary-precision `Int`, UTF-8 `Str`, `List[Str]`, length-delimited `List[Byte]`, `HostHandle`, and `HandleResult[A]`.
- **Generational host leases (`SporeResourceTable`)**: issues opaque `SporeHandle` tokens, validates ownership and slot generations under `acquire`, and drains active `SporeLease` guards before retiring or reusing a closed slot.
- **Event-driven suspension (`SporeWake`)**: host operations may return `SPORE_POLL_PENDING` and retain a cloned `SporeWake *` to resume the instance later via `spore_instance_resume`.
- **Typed C glue generation (`spore_checked_emit_c_header`)**: generates a `<Prefix>HostOps` struct and `<prefix>_register_bindings` helper from a checked platform's monomorphic `pub extern fn` operations and exports.

## Build and link

### Declarative `spore.toml` + `spore build`

Configure C ABI generation directly in your platform and/or application manifest:

```toml
# In a platform's spore.toml:
[platform.c-abi]
prefix = "memory"

# In an application's spore.toml:
[build]
target = "c-abi"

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

## Ownership and thread safety

- A `SporeInstance` is single-threaded and must not be used concurrently from multiple OS threads without external synchronization.
- `SporeInstance` internally retains an `Rc` reference to its `SporeProgram`, so callers may free `SporeProgram` either before or after freeing `SporeInstance`.
- `spore_checked_link` unconditionally takes ownership of `*checked_slot` and `*bindings_slot` and sets both pointers to `NULL`.
