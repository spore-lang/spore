# Releasing Spore

Spore publishes versioned native binary archives (`spore`, `sp`, `sporec`,
`spc`, `sporex`, `spx`, `spore-lsp`) together with PyPI wheels and an sdist
from one workflow: [`.github/workflows/cd-publish.yml`](../.github/workflows/cd-publish.yml),
driven by [`scripts/release.py`](../scripts/release.py) and
[`scripts/smoke.py`](../scripts/smoke.py).

## Supported Targets

| Platform | Native Archive | PyPI Distribution |
| --- | --- | --- |
| Linux x86_64 | `spore-<ver>-x86_64-unknown-linux-musl.tar.gz` | `manylinux_2_17_x86_64` + `musllinux_1_1_x86_64` static wheel |
| Linux aarch64 | `spore-<ver>-aarch64-unknown-linux-musl.tar.gz` | `manylinux_2_17_aarch64` + `musllinux_1_1_aarch64` static wheel |
| macOS arm64 | `spore-<ver>-aarch64-apple-darwin.tar.gz` | `macosx_11_0_arm64` wheel |
| Source | — | `spore_lang-<pep440>.tar.gz` sdist |

Windows builds are intentionally excluded for now.

## Versioning Rules

- Source of truth: `[workspace.package].version` in [`Cargo.toml`](../Cargo.toml).
- Git tags must match `v<version>` exactly and point to a commit on `origin/main`.
- Pre-release SemVer tags map deterministically to PEP 440 (`0.0.1-alpha.1` ->
  `0.0.1a1`, `0.1.0-beta.2` -> `0.1.0b2`, `1.0.0-rc.1` -> `1.0.0rc1`) and are
  marked as GitHub pre-releases without taking the `Latest` tag.

## Pipeline Stages

Pull requests run the build and smoke checks below except for changes that
only add or edit the two top-level READMEs or Markdown guides directly under
`docs/`. Those changes still verify release metadata. When `README.md`
changes, CI also builds the source distribution and checks its README and
PyPI description against the checkout. Tag builds always run the full pipeline.

1. **Prepare & Verify**: Resolves the workspace release version from
   `Cargo.toml`. On `v*` tag pushes, checks tag/version match, `origin/main`
   ancestry, template manifest parsing, `cargo check --workspace --all-targets --locked`,
   and `cargo test --workspace --locked`.
2. **Build & Smoke**: Compiles each of the 3 platforms once (`linux-x86_64`,
   `linux-aarch64`, `macos-arm64`) plus 1 `sdist` job, packages both the native
   archive (including `spore-lsp`) and the PyPI wheel from the same target build
   (dual-tagged `manylinux_2_17` + `musllinux_1_1` on Linux, `MACOSX_DEPLOYMENT_TARGET=11.0`
   on macOS), and validates every artifact through [`scripts/smoke.py`](../scripts/smoke.py)
   (static musl linkage on Linux, archive/wheel/sdist metadata, isolated
   `PATH=""` CLI surface checks for all shipped binaries, self-contained
   `check`/`run`/`build` round-trip, and `spore-lsp` CLI + JSON-RPC handshake).
   Full scaffold and example regression coverage lives in `CI - Tests`
   (`cargo test --workspace --locked`) rather than being repeated across
   packaging jobs.
3. **Assemble**: Produces `release-manifest.json`, `SHA256SUMS`, and a
   checksum-pinned `install.sh`, verifies every local digest, and validates both
   `install.sh` (`file://`) and `spore-lang/setup-spore` (`PATH` resolution) via
   the same [`scripts/smoke.py`](../scripts/smoke.py) suite. Pull requests and
   `workflow_dispatch` rehearsals stop cleanly here.
4. **Publish (`v*` tags only)**:
   - Reconciles local digests against remote PyPI and GitHub Releases state so
     retries are idempotent and refuse mismatched digests or moved tags.
   - Stages a **Draft** GitHub Release with `--verify-tag` (appending GitHub
     auto-generated notes from `.github/release.yml` once a previous published
     release exists).
   - Publishes wheels and sdist to PyPI via OIDC Trusted Publishing (`pypi`
     environment).
   - Attests all release assets with `actions/attest-build-provenance`.
   - Flips the GitHub Release from Draft to Published (`--latest=false` for
     pre-releases).
5. **Post-Publish Distribution Check**: Downloads published assets from GitHub
   Releases on all 3 platforms, checks `SHA256SUMS`, runs the published
   `install.sh` and `spore-lang/setup-spore`, and verifies live PyPI wheel
   installation — all through [`scripts/smoke.py`](../scripts/smoke.py).

## macOS runner selection

The macOS `build` and `distribution` jobs default to GitHub-hosted `macos-26`.
Setting the repository variable `MANIFOLD_MACOS_CD` to `true` routes
same-repository macOS builds (`manifold-macos-arm64-build`) and post-publish
checks (`manifold-macos-arm64-verify`) to disposable Manifold macOS VMs, using
the run-attempt label so Manifold enforces job and revision policy. Fork PRs
always stay on GitHub-hosted runners, and assembly, publication, PyPI OIDC, and
attestations remain on GitHub-hosted Ubuntu. Unset `MANIFOLD_MACOS_CD` to
revert new runs to `macos-26`.

## Consuming Published Releases

- **`install.sh`** (pinned version + SHA-256 verification):
  `curl -fsSL https://github.com/spore-lang/spore/releases/download/v<ver>/install.sh | sh`
- **GitHub Actions** ([`spore-lang/setup-spore`](https://github.com/spore-lang/setup-spore)):
  `uses: spore-lang/setup-spore@v0` with `version: <ver>` (downloads, verifies
  `SHA256SUMS`, caches in `RUNNER_TOOL_CACHE`, and adds all 7 binaries including
  `spore-lsp` to `PATH`).
- **`mise` / `ubi`**: native archives follow Rust target-triple naming
  (`spore-<ver>-<target>.tar.gz` with a `bin/` directory), compatible with
  `mise use github:spore-lang/spore`.
- **PyPI (`spore-lang`)**: `uv tool install 'spore-lang==<pep440>'`.
- **Rust library consumers**: use a pinned Cargo Git dependency with
  `default-features = false` on `sporec-driver` (skips Cranelift and
  `spore-batch` embedding). Internal workspace crates are not published to
  crates.io while `spore-batch` stays `publish = false`.

## Rehearsing and Cutting a Release

- **Rehearse without publishing**: trigger `CD - Publish` manually via
  `workflow_dispatch` on `main` (or open a PR touching packaging/release files).
- **Cut a release**: ensure `[workspace.package].version` in `Cargo.toml` is
  merged on `main`, then push the matching tag:

```sh
git tag -a v0.0.1-alpha.1 -m "Spore v0.0.1-alpha.1"
git push origin v0.0.1-alpha.1
```
