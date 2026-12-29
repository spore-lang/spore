---
name: spore-pre-push-checks
description: Prepare a Spore branch or PR stack for push or review. Choose local checks, assess hosted CI coverage and verify PR requirements.
---

# Spore Pre-Push Checks

## Before pushing

- Inspect `git status --porcelain=v1 -uall` and the intended patch. Compare
  committed work with `git diff <base>...HEAD` against the immediate base.
  Exclude scratch files and unrelated changes. Keep links to internal
  `.agents/notes/` out of formal docs.
- Keep Git hooks enabled and count the checks they actually run. Where
  supported, `git hook list pre-commit` shows hooks registered in Git config
  as well as hook files. Avoid running the same hooks manually before commit.
- Use `mise.toml` and `.github/workflows/` to identify gaps. Choose the
  smallest useful local check, such as the affected regression test.
- Leave routine workspace checks, MSRV and tests to CI when the PR runs
  them. Run the relevant local tasks if CI is unavailable, a failure needs
  reproduction, the changed behavior needs extra coverage, or the user
  requests local verification.
- Check specialized coverage separately. For dependency changes, verify the
  affected lockfiles with `mise run audit:dependencies` unless an equivalent
  audit ran. For packaging changes, check that the affected build and smoke
  jobs run or exercise them locally.

## Verify delivery

Follow `zendev.toml` and `.github/pull_request_template.md`. Check each stack
layer's base and revalidate affected upper layers after lower-layer fixes.

After pushing, verify the remote head and checks for that revision. Reuse
results only when the tested inputs, backend and relevant configuration
match. Distinguish local results from hosted checks. Report pending, skipped
or unavailable coverage explicitly. Confirm required checks before declaring
a PR ready to merge. A passing PR run does not cover a later queue merge.
