# Working on Spore

Human-oriented product overview and installation steps live in
[README.md](README.md). Do not invent language syntax, semantics, or CLI
behavior beyond what the compiler, tests, and sibling `spore-spec` establish.

## Precedence and layout

- This file applies to the entire repository; a more specific `AGENTS.md` in a
  subtree augments or overrides it for that subtree.
- Preserve unrelated working-tree changes and prefer an isolated git worktree
  for edits. Never commit secrets, `.env` files, credentials, or temporary
  build/test artifacts (keep local evidence under the ignored `.artifacts/`).
- Working notes (research, plans, acceptance records) live in `.agents/notes/`,
  indexed by [`.agents/notes/README.md`](.agents/notes/README.md). Read them on
  demand and never treat them as current truth. Formal docs (`docs/`,
  `README.md`, `EVOLUTION.md`, `SECURITY.md`) must not reference notes; only
  `AGENTS.md`, skills, and the notes index may point to them.

## Validation

Use the repository [`mise.toml`](mise.toml) entry points and report only what
actually ran:

- `mise run check` — task validation and all read-only `prek` hooks (formatting,
  Clippy `-D warnings`, TOML, workflows, Markdown, links, secrets)
- `mise run format` — apply explicit Rust and TOML formatting fixes
- `mise run msrv` — check workspace compilation against MSRV (Rust 1.95)
- `mise run test` — run full workspace Rust tests
- `mise run audit:dependencies` — OSV scan of `Cargo.lock` and `uv.lock`
- `mise run coverage` / `mise run package:wheel` — optional coverage or wheel
  build when relevant

## Delivery and pull requests

- Keep each PR focused on one independently verifiable purpose with matching
  tests and docs. Independent changes target `main`; use a linear PR stack only
  for real code dependencies.
- Follow [`.github/pull_request_template.md`](.github/pull_request_template.md)
  (`动机`, `解决方案`, optional `说明` / `后续工作`) and ZenDev title/commit
  conventions configured in [`zendev.toml`](zendev.toml).
- Wait for checks on the current head commit before reporting CI as passing;
  when fixing a stacked PR, repair the owning lower layer first and replay
  upward.
- Record durable direction changes in [EVOLUTION.md](EVOLUTION.md) with real
  dates (`### 触发`, `### 变化`, `### 理由`) and run `zendev evolution check`.
- Report security vulnerabilities privately via [SECURITY.md](SECURITY.md).

## Repository skills

Load the skill matching the task. Combine skills only when work crosses their
boundaries. User-facing language skills live in `skills/`; repository
maintainer skills live in `.agents/skills/`.

| Task | Skill |
| --- | --- |
| Review a PR, commit range, or working-tree change | [spore-code-review](.agents/skills/spore-code-review/SKILL.md) |
| Align compiler, stdlib, and conformance runner with `spore-spec` | [spore-spec-sync](.agents/skills/spore-spec-sync/SKILL.md) |
| Change parser, formatter, typeck, diagnostics, or LSP | [spore-compiler-change](.agents/skills/spore-compiler-change/SKILL.md) |
| Diagnose evaluator, Task VM, or Platform runtime bugs | [spore-runtime-debug](.agents/skills/spore-runtime-debug/SKILL.md) |
| Run final diff, `mise`, packaging, and stack checks | [spore-pre-push-checks](.agents/skills/spore-pre-push-checks/SKILL.md) |

Link to project contracts from skills instead of duplicating them.

## Project contracts

- [Core standard library](stdlib/) and [conformance runners](tools/conformance/README.md)
- [Product overview and packaging](README.md) and [release pipeline](docs/release.md)
- [Project evolution record](EVOLUTION.md)
- [Tooling tasks](mise.toml) and [read-only hooks](prek.toml)
- [Rust toolchain pin](rust-toolchain.toml) and [dependency policy](deny.toml)
- [PR template](.github/pull_request_template.md) and [commit policy](zendev.toml)
