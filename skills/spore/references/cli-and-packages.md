# CLI, Packages, Scripts, Local Caches, and HoleReport v1

Load this reference when working with `spore.toml` projects, lockfiles, `# /// script` headers, `spx` registry tools, trusted publishing, caching checks and builds, or the `HoleReport v1` / `check-fill` protocol.

## Multi-File Platform Projects (`spore.toml`)

```toml
[package]
name = "hello-console"
version = "0.1.0"
type = "application"

[project]
platform = "console"
default-entry = "app"

[entries.app]
path = "main.sp"
binding = "main"

[dependencies]
console = { path = "console" }
```

Common project commands (pass a directory or `spore.toml`, or run inside the project):

```bash
spore fetch path/to/spore.toml          # resolve if unlocked; reject a stale lock
spore sync path/to/spore.toml           # reconcile edited requirements, preferring existing pins
spore sync --locked path/to/spore.toml  # like fetch --locked: restore without changing the lock or reading the index
spore audit path/to/project --json     # inspect assumptions and externs without running code
spore check path/to/project --host host.toml  # check a trusted Spore stdout provider
spore check path/to/spore.toml          # validate project without linking a host
spore test path/to/spore.toml           # run pure `fn test_*() -> Bool` without calling entry or host ops
spore test --native path/to/project     # optional native suite, one fresh runtime per test
spore run path/to/spore.toml -- arg1    # compile natively and execute with application args
spore build path/to/spore.toml -o target/app
```

- `sync`, `remove` and `uninstall` require CLI 0.0.1-alpha.5 or later. On older releases, use `fetch --locked` for a matching lock. Do not substitute `update` for `sync` after edits: it may upgrade unrelated dependencies.
- `spore remove NAME` removes a direct dependency from `spore.toml` unless it is the selected platform. It keeps transitive dependencies that are still needed. For scripts, edit the header directly.
- Review and commit the application's `spore.lock`. Restoring missing sources can require network access even with `--locked`.
- Use `spore add NAME[@REQUIREMENT]` for a new direct registry dependency, and `spore update` only to re-resolve versions deliberately.
- Inspect pins with `spore why NAME --json`. Use `spore sync --dry-run --json` to preview reconciliation or `spore update --dry-run --json` to preview upgrades. Neither installs sources or edits the project. Check `lock_changed` even if `changes` is empty.
- Keep `SPORE_HOME` (default `$HOME/.spore`) consistent between `sync` or `fetch` and later `check`/`test`/`run`/`build` calls.

## Inline Scripts (`# /// script`)

Standalone `.sp` files can declare dependencies and a platform in a leading TOML comment block before the first import or declaration:

```text
#!/usr/bin/env -S spore run --script
# /// script
# requires-spore = ">=0.1.0"
# platform = "basic-cli"
#
# [dependencies]
# basic-cli = "=0.1.0"
# ///
```

- Inline headers share `requires-spore`, `platform`, `entry` (default `main`), `platform-packages`, and `[dependencies]` with `spore.toml`. `requires-spore` checks the installed CLI version and never downloads another compiler.
- Leading `# /// script` headers are auto-detected by `fetch`, `sync`, `check`, `test`, `run`, `build`, `update`, `why`, and `spx`.
- Pass `--script` explicitly in shebangs, to isolate a plain `.sp` file from any surrounding project, or to forward every argument after `FILE.sp` (including `--`, `--fetch`, `--interpret`, and `--allow-*`).
- After editing registry dependencies, run `spore sync --script FILE.sp` and commit the sidecar `FILE.sp.lock` next to `FILE.sp`.
- Put host grants (`--allow-*`) **before** the script path; metadata cannot grant permissions.

## Shortcuts, Registry Tools (`spx`), and Trusted Publishing

- Installed CLI shortcuts: `sp` is `spore`; `spx` and `sporex` are `spore x`; `spc` is the compiler `sporec`.
- Use `spore search [QUERY] --json` to check package and tool pins without downloading sources. This does not check compiler compatibility.
- `spore install NAME` prepares a registry tool for offline `spx NAME`, without executing it or changing `PATH`. Repeat to upgrade the default; an exact install only prepares `spx NAME@VERSION`. `search`, `install` and automatic remote tag recovery require CLI 0.0.1-alpha.4 or later.
- `spore uninstall NAME` removes all prepared versions offline. Use `NAME@VERSION` for just one exact version. Removing the default never selects a replacement. This leaves project dependencies and shared caches intact; use `spore remove` for a project dependency.
- `spore x` (`spx`) runs an explicit local path (`spx ./path`) or an already-prepared registry tool (`spx name`).
- **Never add `--fetch` implicitly**: `spx --fetch` authorizes fetching **and executing** a tool with its own lock. An unversioned fetch prefers a stable release, falling back to the newest active prerelease if no stable release exists. Put host grants before the target, never in application arguments.
- For trusted registry publication, use `spore publish --dry-run` to preview committed sources. Only trigger releases on explicit user request: push the registered release tag (e.g. `vX.Y.Z`) to run GitHub Actions OIDC (`id-token: write`), or run `spore publish` inside that registered workflow. Only `published` confirms an active pin. On `accepted` or `unknown`, check `spore publish --status` at the same commit; never move the tag.

## Native Builds and Local Caches

- `spore build` and `spore run` (including `--script`) compile to machine code via Cranelift and the smallest fitting prelinked managed runtime (256 KiB, 4 MiB, 16 MiB or 32 MiB of reserved text). A build failure never selects the interpreter automatically.
- Report native build errors rather than silently switching modes to make a test pass. For differential checks, run the exact same inputs and explicit grants with `spore run --interpret` (or `spore run --interpret --script`).
- Unix enables `check` (warning-free checks) and `native` (builds and runs) by default. In `~/.config/spore/config.toml`, list the caches you want under `[cache]`. For example, `enabled = ["check"]` selects only checks and `enabled = []` disables both. Use a trusted private directory outside the checkout (default `~/.cache/spore`).
- `SPORE_CACHE` replaces the list for one command with comma-separated names (e.g. `check,native`), `all` or `off`. `SPORE_CACHE_DIR` overrides only `dir`. To recheck proofs unconditionally, use `SPORE_CACHE=off spore check PATH`. Native hits verify executables. Both caches invalidate on source edits, even to erased proofs.
- `spore cache stats` shows effective settings and usage. In `[cache]`, use `report = true` for stderr traces, `read-only = true` to prevent writes, `salt` to isolate keys and `native-bytes` for the native budget. Preview native eviction with `spore cache gc --dry-run`.

## HoleReport v1

`spore check --json PATH` exits nonzero on `@{}` and attaches a `hole` object to the `unsolved_hole` diagnostic. Checking stops at the first error; `_` never gets a hole ID.

Required fields on `diagnostics[i].hole` (and LSP diagnostic `data`):

| Field | JSON type | Meaning |
| --- | --- | --- |
| `schema_version` | integer | `1`. Reject unknown versions; ignore extra fields within v1. |
| `id` | string | Opaque ID bound to the hole's file/offset, ordered sources, resolved manifests, and lockfile. |
| `byte_start`, `byte_end` | integers | Zero-based half-open UTF-8 byte span of `@{}` in the target file. |
| `definition` | string or null | Unqualified name of the enclosing module or type member if supported, else `null`. |
| `expected_type` | string or null | Displayed goal type, or `null` when synthesis is required. |
| `static_position` | boolean | Whether the hole occurs in a static position. |
| `bindings` | array | Visible locals (`name`, `ty`, `erased`); erased bindings are not runtime inputs. |
| `evidence` | array of strings | Distinct branch propositions currently in scope (display only, no proof search). |
| `related_signatures` | array of strings | Same-scope signature hints mentioning the enclosing declaration name (non-exhaustive). |

`check-fill` rules:

```bash
spore check-fill PATH --hole ID --expr 'EXPRESSION'          # preview JSON edit in memory
spore check-fill --script FILE.sp --hole ID --expr 'EXPR'    # script mode must match `check --script`
spore check-fill PATH --hole ID --expr 'EXPRESSION' --apply  # write only after explicit author approval
```

- Eligible targets are bodies of module- or type-scoped `fn`, `static`, `method`, and `property` declarations (signatures, local declarations, assertions, and `test_*` are report-only).
- Use the exact same target and mode (`--script` or project root, not an isolated project source file) for both `check --json` and `check-fill`.
- A candidate expression cannot introduce a new `@{}` hole, `axiom`, `primitive`, or `import`, and the entire modified snapshot must pass checking with zero remaining holes.
- Without `--apply`, `check-fill` checks in memory and prints one JSON edit (`file`, `byte_start`, `byte_end`, `replacement`). An ID detects staleness; it is **not** write authorization—only pass `--apply` after explicit author approval of that exact reviewed expression.
