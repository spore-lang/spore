# Working on Spore

`spore-spec` owns language rules, expected results and proofs. This repo owns
the implementation, standard library and observers. Investigate disagreements;
never weaken a claim to make the implementation pass. Only run a spec checkout
you trust. Check CLI behavior against the implementation and tests.

Prefer an isolated worktree and preserve unrelated changes. Keep local evidence
in `.artifacts/`. Never commit secrets. [Report vulnerabilities privately](SECURITY.md).
Use the [mise tasks](mise.toml) for validation and report only what ran.

List working notes in the [notes index](.agents/notes/README.md). They are not
a specification; do not link to them from formal docs. Use real dates in
[EVOLUTION.md](EVOLUTION.md) for changes in project direction, not routine edits.

Use the [CodSpeed report](docs/benchmarks.md) for PR comparisons with main.
Use Linux CPU simulation for type checking and the segment and buffer loops.
Use Manifold macOS walltime for the CLI and Mathlib consumer. Coordinate local
performance experiments so only one runs at a time.

## Maintainer skills

Read only the relevant skills under `.agents/skills/`:

- [Review a diff or PR](.agents/skills/spore-code-review/SKILL.md)
- [Sync the compiler, stdlib or observers with `spore-spec`](.agents/skills/spore-spec-sync/SKILL.md)
- [Change the parser, formatter, type checker, diagnostics or LSP](.agents/skills/spore-compiler-change/SKILL.md)
- [Debug evaluation, Task execution or Platform hosts](.agents/skills/spore-runtime-debug/SKILL.md)
- [Check a branch or PR stack before pushing](.agents/skills/spore-pre-push-checks/SKILL.md)
- [Verify discrete decision kernels or configuration matrices with Spore](.agents/skills/spore-verify/SKILL.md)

For writing Spore programs, use [skills/spore](skills/spore/SKILL.md); for
external and repository decision-kernel formal contracts or differential verification, use
[skills/spore-verify](skills/spore-verify/SKILL.md) (also linked at
[.agents/skills/spore-verify](.agents/skills/spore-verify/SKILL.md)), keeping
temporary `.sp` specs in scratch outside Git (`.git/spore-verify/` or `/tmp/spore-verify/`).

See the [standard library](stdlib/) and [release pipeline](docs/release.md).
