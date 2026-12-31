# Mycelium

Repository maintenance tool written in Spore on top of a thin, capability-bounded Rust host ([`crates/sporec-driver/examples/mycelium.rs`](../../crates/sporec-driver/examples/mycelium.rs)).

## Commands

Run from the repository root:

```sh
cargo run --quiet --locked -p sporec-driver --example mycelium -- check-skills
cargo run --quiet --locked -p sporec-driver --example mycelium -- check-skills --metadata-only
```

Or via `mise`:

```sh
mise run check:skills
```

## Architecture

- **Pure Spore logic (`src/text.sp`, `src/frontmatter.sp`, `src/markdown.sp`, `src/main.sp`)**: YAML frontmatter parsing, Markdown fenced-block and link extraction, GitHub-style heading slugging, and CLI argument parsing. Pure `test_*` functions run under `spore test tools/mycelium/spore.toml`.
- **Workflow orchestration (`src/skills.sp`)**: validates `skills/` and `.agents/skills/` containment, compiles and tests every fenced `spore` code block under `skills/`, and runs the verification suite for [`skills/spore-verify/scripts/spore_check.sh`](../../skills/spore-verify/scripts/spore_check.sh).
- **Platform boundary (`platform/src/native.sp`, `platform/src/mycelium.sp`, `platform/src/bridge.sp`)**: exposes only repo-root-bounded file inspection, link resolution, and subprocess execution for `spore` and `spore_check.sh`.

## Testing

```sh
cargo run --quiet --locked --bin spore -- check tools/mycelium/spore.toml
cargo run --quiet --locked --bin spore -- test tools/mycelium/spore.toml
cargo test --locked -p sporec-driver --example mycelium
```
