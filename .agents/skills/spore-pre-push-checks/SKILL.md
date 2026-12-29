---
name: spore-pre-push-checks
description: Run final pre-submit hygiene, `mise` static/test/packaging gates, commit and PR policy compliance, and stacked branch consistency checks for a Spore branch or PR stack. Use right before pushing or updating a PR; not for early design, routine edits, or deep soundness/defect code review (use `spore-code-review`).
---

# Spore Pre-Push Checks

Verify that a branch or PR stack is clean, reproducible, and compliant with
repository policy before pushing or requesting review.

## 1. Check working-tree and diff hygiene

- Run `git status --porcelain=v1 -uall` and confirm no untracked scratch files,
  local build/artifact outputs, or unrelated edits are staged or committed.
- Review `git diff --stat <base>..HEAD` to ensure every changed file belongs to
  the PR's single stated purpose.
- Confirm no formal documentation links to internal working notes under
  `.agents/notes/`.

## 2. Run required repository gates

Inspect root `mise.toml` for the current task definitions and run the required
gates, recording exact results:

- `mise run check` — validates tool/task/hook configuration and runs all
  read-only pre-commit hooks; CI also enforces GitHub Actions workflow linting.
- `mise run msrv` — verifies workspace compilation against the repository's
  pinned MSRV toolchain with `--locked`.
- `mise run test` — runs the full workspace Rust test suite with `--locked`.
- When dependency manifests or lockfiles changed, also run the dependency audit
  task; when packaging behavior changed, run the packaging build/smoke checks
  defined in `mise.toml` or verify hosted release smoke jobs.

Report any skipped or unavailable gate explicitly instead of implying it ran.

## 3. Check PR, commit, and stack contracts

- Match commit messages and PR titles to the repository's commit-message policy
  (check root `zendev.toml` and commit-msg hook configuration).
- Match PR descriptions to the exact headings and required sections in the
  repository's pull request template (under `.github/`) using concise
  final-state facts—no task diaries or stale CI claims from older commits.
- For stacked PRs: verify each layer's base branch matches the immediately
  preceding layer, replay upper layers cleanly after any lower-layer fix, and
  confirm all required branch-protection checks pass on the current head SHA.
- After pushing, wait for CI checks on the current head SHA to complete before
  reporting green status.
