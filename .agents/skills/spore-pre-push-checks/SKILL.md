---
name: spore-pre-push-checks
description: Run final pre-submit hygiene, `mise` static/test/packaging gates, commit and PR policy compliance, and stacked branch consistency checks for a Spore branch or PR stack. Use right before pushing or updating a PR; not for early design, routine edits, or deep soundness/defect code review (use `spore-code-review`).
---

# Spore Pre-Push Checks

Verify that a branch or PR stack is clean, reproducible, and compliant with
repository policy before pushing or requesting review.

## 1. Check working-tree and diff hygiene

- Run `git status --porcelain=v1 -uall` and confirm no untracked scratch files,
  `.artifacts/` outputs, or unrelated edits are staged or committed.
- Review `git diff --stat <base>..HEAD` to ensure every changed file belongs to
  the PR's single stated purpose.
- Confirm no formal doc (`README.md`, `EVOLUTION.md`, `SECURITY.md`, `docs/`)
  links to `.agents/notes/`.

## 2. Run required repository gates

Run checks via [`mise.toml`](../../../mise.toml) and record exact results:

- `mise run check` — validates `mise.toml`, `prek.toml`, and all read-only
  pre-commit hooks (Rust fmt/clippy, TOML, GitHub Actions `zizmor`, Markdown
  `rumdl`/`lychee`, `shellcheck`, skill self-containment and code-block checks,
  `gitleaks`, `typos`); CI also runs the official `jdx/arbitre` action for
  GitHub Actions workflow linting.
- `mise run msrv` — verifies workspace compilation against Rust 1.95 with
  `--locked`.
- `mise run test` — runs the full workspace Rust test suite with `--locked`.
- When `Cargo.toml`, `Cargo.lock`, `uv.lock`, or `pyproject.toml` changed: also
  run `mise run audit:dependencies` and, when packaging behavior changed,
  `mise run package:wheel` (or verify hosted `CD - Publish` wheel smoke tests).

Report any skipped or unavailable gate explicitly instead of implying it ran.

## 3. Check PR, commit, and stack contracts

- Commit messages and PR titles must match [`zendev.toml`](../../../zendev.toml)
  (`zendev` profile).
- PR descriptions must use the exact headings in
  [`.github/pull_request_template.md`](../../../.github/pull_request_template.md)
  (`## 动机`, `## 解决方案`, optional `## 说明` / `## 后续工作`) with concise
  final-state facts—no task diaries or stale CI claims from older commits.
- For stacked PRs: verify the base branch matches the immediately preceding
  layer, replay upper layers cleanly after any lower-layer fix, and preserve the
  required `main` ruleset status checks (`PR message`, `Pre-commit Checks`,
  `MSRV (Rust 1.95)`, `Tests`).
- After pushing, wait for CI checks on the current head SHA to complete before
  reporting green status.
