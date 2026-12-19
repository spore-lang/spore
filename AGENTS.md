# AGENTS.md

Repository-wide standing orders for coding agents working on Spore.

Human-oriented product overview and install paths live in [`README.md`](./README.md).
Do not invent language syntax, effects, or CLI behavior beyond what README, the
compiler, and tests show.

## Precedence

- This file applies to the entire repository.
- A more specific `AGENTS.md` in a subtree, when present, augments or overrides
  this file for that subtree.
- Follow the user's explicit task and preserve unrelated work.

## Working rules

- Prefer a dedicated git worktree for edits; do not disturb unrelated
  uncommitted work in the main worktree.
- Do not commit secrets, `.env` files, or credentials.
- Keep facts in one authoritative place and link instead of copying.
- Working notes (research, plans, acceptance records) live in `.agents/notes/`;
  read them on demand and never treat them as current truth. Formal docs
  (`docs/`, README, SECURITY, site pages) must not reference notes; only
  AGENTS.md, skills, and a notes index may point to them.
- When user-facing install steps or surface syntax change, update `README.md`
  in the same change.

## Validation

Use the repository `mise.toml` entry points and report what actually ran:

- `mise run format` — apply Rust and TOML formatting fixes
- `mise run check` — run task validation and read-only `prek` hooks (including `cargo fmt --check` and Clippy `-D warnings`)
- `mise run test` — run full workspace Rust tests
- `mise run msrv` — check workspace compilation against MSRV (Rust 1.95)

Coverage (`mise run coverage`) and dependency audit (`mise run audit:dependencies`)
are optional when relevant; do not claim they ran unless they did.

## Security

Report vulnerabilities **privately** via [`SECURITY.md`](./SECURITY.md)
(GitHub Security Advisories). Do not open public issues for security findings.

## Pull requests

- Keep the change focused.
- Use [`.github/pull_request_template.md`](./.github/pull_request_template.md)
  (`Summary`, `Validation`, `Notes`).
- In the PR, state what changed, what was validated, and what was not verified.

## Project evolution

[EVOLUTION.md](EVOLUTION.md) preserves the project origin and changes in direction. Append real dates with `### 触发`, `### 变化`, and `### 理由`, consolidate same-day entries, and run `zendev evolution check` after editing. Historical status does not replace current implementation or acceptance evidence.
