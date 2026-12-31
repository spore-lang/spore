# Mycelium

Repository maintenance tool written in Spore on top of a thin, capability-bounded Rust host ([`crates/sporec-driver/examples/mycelium.rs`](../../crates/sporec-driver/examples/mycelium.rs)).

## Commands

Run from the repository root:

```sh
cargo run --quiet --locked -p sporec-driver --example mycelium -- check-skills
cargo run --quiet --locked -p sporec-driver --example mycelium -- check-skills --metadata-only
cargo run --quiet --locked -p sporec-driver --example mycelium -- check-release --dist dist/release --tag v0.0.1-alpha.6
```

Or via `mise`:

```sh
mise run check:skills
```

## Architecture

- **Shared libraries (`spore-lang/x`)**: `result`, `text`, `json`, `frontmatter`, `markdown`, and `cli` come from the pinned [`spore-lang/x`](https://github.com/spore-lang/x) package declared in `spore.toml`.
- **Workflow orchestration (`src/main.sp`, `src/skills.sp`, `src/release.sp`)**:
  - `main.sp`: subcommand dispatch and flag wiring on top of `cli.parse_flags`.
  - `check-skills`: validates `skills/` and `.agents/skills/` containment, compiles and tests every fenced `spore` code block under `skills/`, and runs the verification suite for [`skills/spore-verify/scripts/spore_check.sh`](../../skills/spore-verify/scripts/spore_check.sh).
  - `check-release`: offline release bundle verification kernel (SemVer to PEP 440 mapping, native target & Python wheel/sdist matrices, `release-manifest.json` schema, `install.sh` version/tag/asset/SHA-256 pins, directory inventory, and `SHA256SUMS` digest verification).
- **Platform boundary (`platform/src/native.sp`, `platform/src/mycelium.sp`, `platform/src/bridge.sp`)**: exposes only repo-root-bounded file inspection, link resolution, read-only release directory hashing/reading, and subprocess execution for `spore` and `spore_check.sh`.

## Testing

```sh
cargo run --quiet --locked --bin spore -- fetch tools/mycelium
cargo run --quiet --locked --bin spore -- check tools/mycelium/spore.toml
cargo run --quiet --locked --bin spore -- test tools/mycelium/spore.toml
cargo test --locked -p sporec-driver --example mycelium
```
