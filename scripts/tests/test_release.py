"""Unit tests for scripts/release.py."""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import release  # noqa: E402


COMMIT_A = "a" * 40
TAG_OBJ_A = "b" * 40


def make_fake_repo(root: Path, version: str = "0.0.1-alpha.1") -> None:
    (root / "Cargo.toml").write_text(
        f'[workspace.package]\nversion = "{version}"\n', encoding="utf-8"
    )
    (root / "LICENSE").write_text("MIT\n", encoding="utf-8")
    (root / "README.md").write_text("# Spore\n", encoding="utf-8")
    tpl = root / "crates" / "spore" / "src" / "exec" / "template"
    tpl.mkdir(parents=True, exist_ok=True)
    (tpl / "spore.toml").write_text('[package]\nname = "app-name"\n', encoding="utf-8")
    (tpl / "spore.lock").write_text("format = 1\n", encoding="utf-8")


def make_fake_bins(bin_dir: Path, version: str) -> None:
    bin_dir.mkdir(parents=True, exist_ok=True)
    for name in release.BINARIES:
        path = bin_dir / name
        path.write_text(
            f"#!/bin/sh\necho '{name} {version}'\n",
            encoding="utf-8",
        )
        path.chmod(0o755)


def build_assembled_release(
    root: Path, version: str = "0.0.1-alpha.1", commit: str = COMMIT_A
) -> tuple[Path, Path]:
    make_fake_repo(root, version=version)
    pep440 = release.semver_to_pep440(version)
    bin_dir = root / "fake-bins"
    make_fake_bins(bin_dir, version)

    input_dir = root / "inputs"
    for target in release.NATIVE_TARGETS:
        release.pack_native(
            repo_root=root,
            target=target,
            bin_dir=bin_dir,
            out_dir=input_dir / f"native-{target}",
            commit=commit,
            rustc_version="rustc 1.95.0",
        )

    wheel_files = [
        f"spore_lang-{pep440}-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.whl",
        f"spore_lang-{pep440}-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.whl",
        f"spore_lang-{pep440}-py3-none-macosx_11_0_arm64.whl",
    ]
    for wheel in wheel_files:
        wdir = input_dir / f"wheel-{wheel}"
        wdir.mkdir(parents=True, exist_ok=True)
        (wdir / wheel).write_bytes(f"wheel:{wheel}".encode("utf-8"))
    sdir = input_dir / "sdist"
    sdir.mkdir(parents=True, exist_ok=True)
    (sdir / f"spore_lang-{pep440}.tar.gz").write_bytes(b"sdist-payload")

    out_dir = root / "dist" / "release"
    pypi_dir = root / "dist" / "pypi"
    release.assemble_release(
        repo_root=root,
        input_dir=input_dir,
        out_dir=out_dir,
        pypi_dir=pypi_dir,
        commit=commit,
        repo="spore-lang/spore",
    )
    return out_dir, pypi_dir


class FakeGitHub:
    def __init__(self, tag: str, tag_object: str) -> None:
        self.tag = tag
        self.tag_object = tag_object
        self.release: dict | None = None
        self.calls: list[tuple[str, ...]] = []

    def __call__(self, *args: str) -> str:
        self.calls.append(args)
        if args[:2] == ("api", f"repos/spore-lang/spore/git/ref/tags/{self.tag}"):
            return self.tag_object
        if args[:3] == ("api", "--paginate", "repos/spore-lang/spore/releases?per_page=100"):
            if self.release is None:
                return ""
            return str(self.release["id"])
        if args[:2] == ("api", "repos/spore-lang/spore/releases/42"):
            assert self.release is not None
            return json.dumps(self.release)
        if args[:2] == ("release", "create"):
            prerelease = "--prerelease=true" in args
            self.release = {
                "id": 42,
                "tag_name": self.tag,
                "draft": True,
                "prerelease": prerelease,
                "html_url": f"https://github.com/spore-lang/spore/releases/tag/{self.tag}",
                "assets": [],
            }
            return ""
        if args[:2] == ("release", "upload"):
            assert self.release is not None
            idx = args.index("--repo") + 2
            for file_str in args[idx:]:
                path = Path(file_str)
                digest = "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()
                self.release["assets"] = [
                    a for a in self.release["assets"] if a["name"] != path.name
                ]
                self.release["assets"].append({"name": path.name, "digest": digest})
            return ""
        if args[:2] == ("release", "edit"):
            assert self.release is not None
            if "--draft=false" in args:
                self.release["draft"] = False
            if "--prerelease=true" in args:
                self.release["prerelease"] = True
            elif "--prerelease=false" in args:
                self.release["prerelease"] = False
            if "--latest=true" in args:
                self.release["latest"] = True
            elif "--latest=false" in args:
                self.release["latest"] = False
            return ""
        raise AssertionError(f"Unexpected gh invocation: {args!r}")


class ReleaseTests(unittest.TestCase):
    def test_semver_to_pep440(self) -> None:
        self.assertEqual(release.semver_to_pep440("0.0.1-alpha.1"), "0.0.1a1")
        self.assertEqual(release.semver_to_pep440("0.2.0-beta.3"), "0.2.0b3")
        self.assertEqual(release.semver_to_pep440("1.0.0-rc.1"), "1.0.0rc1")
        self.assertEqual(release.semver_to_pep440("1.2.3"), "1.2.3")
        for bad in ("0.0.1-dev.1", "v1.0.0", "1.0", "1.0.0+build.1", "01.0.0"):
            with self.assertRaises(ValueError, msg=bad):
                release.semver_to_pep440(bad)

    def test_pack_assemble_and_local_installer(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dist_dir, pypi_dir = build_assembled_release(root, version="0.0.1-alpha.1")

            self.assertEqual(len(list(pypi_dir.iterdir())), 4)
            manifest = release.verify_local_release(
                dist_dir,
                expected_tag="v0.0.1-alpha.1",
                expected_commit=COMMIT_A,
                expected_repo="spore-lang/spore",
            )
            self.assertTrue(manifest["prerelease"])
            self.assertEqual(manifest["pep440Version"], "0.0.1a1")

            # Verify archive structure includes all 7 binaries + build.json.
            sample = dist_dir / "spore-0.0.1-alpha.1-aarch64-apple-darwin.tar.gz"
            with tarfile.open(sample, "r:gz") as tar:
                names = set(tar.getnames())
            for binary in release.BINARIES:
                self.assertIn(f"spore-0.0.1-alpha.1-aarch64-apple-darwin/bin/{binary}", names)
            self.assertIn("spore-0.0.1-alpha.1-aarch64-apple-darwin/build.json", names)

            # Test install.sh on current Unix host via file:// and verify tamper rejection.
            target = release.host_target()
            if target is not None:
                install_dir = root / "installed"
                env = os.environ.copy()
                env["SPORE_BASE_URL"] = f"file://{dist_dir.resolve()}"
                env["SPORE_INSTALL_DIR"] = str(install_dir)
                run = subprocess.run(
                    ["sh", str(dist_dir / "install.sh")],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(run.returncode, 0, run.stderr)
                for binary in release.BINARIES:
                    self.assertTrue((install_dir / binary).is_file())
                out = subprocess.check_output([str(install_dir / "spore")], text=True)
                self.assertIn("0.0.1-alpha.1", out)

                # Tampering with the archive must fail SHA-256 verification.
                bad_dir = root / "tampered"
                bad_dir.mkdir()
                archive_name = release.native_archive_name("0.0.1-alpha.1", target)
                (bad_dir / archive_name).write_bytes(b"corrupted")
                env["SPORE_BASE_URL"] = f"file://{bad_dir.resolve()}"
                bad = subprocess.run(
                    ["sh", str(dist_dir / "install.sh")],
                    env=env,
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(bad.returncode, 0)
                self.assertIn("SHA-256 mismatch", bad.stderr)

    def test_verify_state_and_idempotent_draft_to_publish(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dist_dir, _ = build_assembled_release(root, version="0.0.1-alpha.1")
            manifest = json.loads((dist_dir / "release-manifest.json").read_text(encoding="utf-8"))
            gh = FakeGitHub("v0.0.1-alpha.1", TAG_OBJ_A)

            # 1. Clean initial state (neither PyPI nor GitHub published).
            state = release.verify_state(
                dist_dir=dist_dir,
                tag="v0.0.1-alpha.1",
                commit=COMMIT_A,
                tag_object=TAG_OBJ_A,
                repo="spore-lang/spore",
                artifact_only=False,
                pypi_fetcher=lambda _pkg, _ver: None,
                gh=gh,
            )
            self.assertFalse(state["pypiPublished"])
            self.assertFalse(state["githubReleaseExists"])
            self.assertFalse(state["githubPublished"])

            # 2. Stage draft creates release and uploads all assets.
            staged = release.stage_or_publish_github(
                dist_dir=dist_dir,
                tag="v0.0.1-alpha.1",
                commit=COMMIT_A,
                tag_object=TAG_OBJ_A,
                repo="spore-lang/spore",
                publish=False,
                gh=gh,
            )
            self.assertTrue(staged["draft"])
            self.assertTrue(staged["prerelease"])

            # 3. Partial asset rerun uploads only missing files.
            gh.release["assets"].pop()  # type: ignore[index]
            upload_count_before = sum(1 for c in gh.calls if c[:2] == ("release", "upload"))
            release.stage_or_publish_github(
                dist_dir=dist_dir,
                tag="v0.0.1-alpha.1",
                commit=COMMIT_A,
                tag_object=TAG_OBJ_A,
                repo="spore-lang/spore",
                publish=False,
                gh=gh,
            )
            upload_calls = [c for c in gh.calls if c[:2] == ("release", "upload")]
            self.assertEqual(len(upload_calls), upload_count_before + 1)
            # Only the 1 missing asset was uploaded.
            last_upload = upload_calls[-1]
            uploaded_paths = last_upload[last_upload.index("--repo") + 2 :]
            self.assertEqual(len(uploaded_paths), 1)

            # 4. Simulate PyPI now holding all 4 verified artifacts.
            pypi_payload = {
                "urls": [
                    {"filename": item["asset"], "digests": {"sha256": item["sha256"]}}
                    for item in manifest["python"]
                ]
            }
            state_after_pypi = release.verify_state(
                dist_dir=dist_dir,
                tag="v0.0.1-alpha.1",
                commit=COMMIT_A,
                tag_object=TAG_OBJ_A,
                repo="spore-lang/spore",
                artifact_only=False,
                pypi_fetcher=lambda _pkg, _ver: pypi_payload,
                gh=gh,
            )
            self.assertTrue(state_after_pypi["pypiPublished"])
            self.assertTrue(state_after_pypi["githubReleaseExists"])
            self.assertFalse(state_after_pypi["githubPublished"])

            # 5. Publish flips draft -> published with prerelease=true, latest=false.
            published = release.stage_or_publish_github(
                dist_dir=dist_dir,
                tag="v0.0.1-alpha.1",
                commit=COMMIT_A,
                tag_object=TAG_OBJ_A,
                repo="spore-lang/spore",
                publish=True,
                gh=gh,
            )
            self.assertFalse(published["draft"])
            self.assertTrue(published["prerelease"])
            self.assertFalse(published["latest"])

            # 6. Full rerun after complete publish is a verified no-op.
            final_state = release.verify_state(
                dist_dir=dist_dir,
                tag="v0.0.1-alpha.1",
                commit=COMMIT_A,
                tag_object=TAG_OBJ_A,
                repo="spore-lang/spore",
                artifact_only=False,
                pypi_fetcher=lambda _pkg, _ver: pypi_payload,
                gh=gh,
            )
            self.assertTrue(final_state["githubPublished"])
            self.assertTrue(final_state["pypiPublished"])

    def test_stable_release_sets_latest_and_detects_tampering(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dist_dir, _ = build_assembled_release(root, version="1.0.0")
            gh = FakeGitHub("v1.0.0", TAG_OBJ_A)
            release.stage_or_publish_github(
                dist_dir=dist_dir,
                tag="v1.0.0",
                commit=COMMIT_A,
                tag_object=TAG_OBJ_A,
                repo="spore-lang/spore",
                publish=False,
                gh=gh,
            )
            published = release.stage_or_publish_github(
                dist_dir=dist_dir,
                tag="v1.0.0",
                commit=COMMIT_A,
                tag_object=TAG_OBJ_A,
                repo="spore-lang/spore",
                publish=True,
                gh=gh,
            )
            self.assertFalse(published["prerelease"])
            self.assertTrue(published["latest"])

            # Moving remote tag fails immediately.
            gh.tag_object = "c" * 40
            with self.assertRaisesRegex(ValueError, "changed during release"):
                release.verify_remote_tag("spore-lang/spore", "v1.0.0", TAG_OBJ_A, gh=gh)

            # Divergent PyPI digest fails immediately.
            gh.tag_object = TAG_OBJ_A
            manifest = json.loads((dist_dir / "release-manifest.json").read_text(encoding="utf-8"))
            bad_pypi = {
                "urls": [
                    {
                        "filename": manifest["python"][0]["asset"],
                        "digests": {"sha256": "0" * 64},
                    }
                ]
            }
            with self.assertRaisesRegex(ValueError, "digest mismatch"):
                release.check_pypi_state(manifest, fetcher=lambda _p, _v: bad_pypi)

            # Divergent GitHub asset digest fails immediately.
            gh.release["assets"][0]["digest"] = "sha256:" + ("0" * 64)  # type: ignore[index]
            with self.assertRaisesRegex(ValueError, "differs from verified artifact"):
                release.missing_github_assets(
                    gh.release, release.expected_release_digests(dist_dir)  # type: ignore[arg-type]
                )

    def test_verify_tag_checks_ancestry_and_version_match(self) -> None:
        clean_env = {
            k: v
            for k, v in os.environ.items()
            if not k.startswith("GIT_")
        }
        clean_env["GIT_CONFIG_NOSYSTEM"] = "1"
        clean_env["GIT_CONFIG_GLOBAL"] = os.devnull

        def git_in(cwd: Path, *args: str) -> None:
            subprocess.run(
                ["git", *args],
                cwd=cwd,
                env=clean_env,
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            make_fake_repo(root, version="0.1.0")
            git_in(root, "init", "-b", "main")
            git_in(root, "config", "user.email", "ci@example.test")
            git_in(root, "config", "user.name", "CI")
            git_in(root, "add", ".")
            git_in(root, "commit", "-m", "init")
            git_in(root, "tag", "v0.1.0")

            old_git = {k: os.environ.pop(k) for k in list(os.environ) if k.startswith("GIT_")}
            try:
                rc = release.main(
                    [
                        "verify-tag",
                        "--tag",
                        "v0.1.0",
                        "--repo-root",
                        str(root),
                        "--main-ref",
                        "main",
                    ]
                )
                self.assertEqual(rc, 0)

                bad = release.main(
                    [
                        "verify-tag",
                        "--tag",
                        "v0.2.0",
                        "--repo-root",
                        str(root),
                        "--main-ref",
                        "main",
                    ]
                )
                self.assertEqual(bad, 1)

                # A tag on a side branch not merged into main must be rejected.
                git_in(root, "checkout", "-b", "side")
                make_fake_repo(root, version="0.1.1")
                git_in(root, "add", ".")
                git_in(root, "commit", "-m", "side")
                git_in(root, "tag", "v0.1.1")
                unmerged = release.main(
                    [
                        "verify-tag",
                        "--tag",
                        "v0.1.1",
                        "--repo-root",
                        str(root),
                        "--main-ref",
                        "main",
                    ]
                )
                self.assertEqual(unmerged, 1)
            finally:
                os.environ.update(old_git)

    def test_setup_spore_action_installer(self) -> None:
        action_dir = SCRIPTS_DIR.parent / "actions" / "setup-spore"
        if str(action_dir) not in sys.path:
            sys.path.insert(0, str(action_dir))
        import install as setup_install

        target = release.host_target()
        if target is None:
            self.skipTest("unsupported host platform")

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dist_dir, _ = build_assembled_release(root, version="0.0.1-alpha.1")
            cache_dir = root / "tool-cache"
            gh_path = root / "github_path"
            gh_out = root / "github_output"
            env = {
                "INPUT_VERSION": "v0.0.1-alpha.1",
                "INPUT_BASE_URL": f"file://{dist_dir.resolve()}",
                "RUNNER_TOOL_CACHE": str(cache_dir),
                "GITHUB_PATH": str(gh_path),
                "GITHUB_OUTPUT": str(gh_out),
            }
            version, bin_dir = setup_install.install_spore(env)
            self.assertEqual(version, "0.0.1-alpha.1")
            self.assertEqual(gh_path.read_text(encoding="utf-8").strip(), str(bin_dir))
            self.assertIn("version=0.0.1-alpha.1\n", gh_out.read_text(encoding="utf-8"))
            for name in release.BINARIES:
                self.assertTrue((bin_dir / name).is_file())

            # Tampered archive must fail checksum validation before unpacking.
            bad_cache = root / "bad-cache"
            bad_dist = root / "bad-dist"
            bad_dist.mkdir()
            archive = release.native_archive_name("0.0.1-alpha.1", target)
            (bad_dist / archive).write_bytes(b"tampered")
            (bad_dist / "SHA256SUMS").write_text(
                (dist_dir / "SHA256SUMS").read_text(encoding="utf-8"), encoding="utf-8"
            )
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                setup_install.install_spore(
                    {
                        "INPUT_VERSION": "0.0.1-alpha.1",
                        "INPUT_BASE_URL": f"file://{bad_dist.resolve()}",
                        "RUNNER_TOOL_CACHE": str(bad_cache),
                    }
                )


if __name__ == "__main__":
    unittest.main()
