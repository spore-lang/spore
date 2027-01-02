"""Exercise release verification offline, including self-consistent bad manifests."""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

RELEASE = [sys.executable, "-I", str(Path(__file__).with_name("release.py"))]
SCRIPTS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS_DIR))
import release as release_mod  # noqa: E402


class ReleaseTests(unittest.TestCase):
    def test_verify_state_requires_the_assembled_python_matrix(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src, dist, pypi = root / "input", root / "dist", root / "pypi"
            src.mkdir()
            (root / "Cargo.toml").write_text('[workspace.package]\nversion="1.2.3"\n')
            for target in (
                "x86_64-unknown-linux-musl",
                "aarch64-unknown-linux-musl",
                "aarch64-apple-darwin",
            ):
                (src / f"spore-1.2.3-{target}.tar.gz").write_bytes(b"native")
            for platform in (
                "manylinux_2_17_x86_64.musllinux_1_1_x86_64",
                "manylinux_2_17_aarch64.musllinux_1_1_aarch64",
                "macosx_11_0_arm64",
            ):
                (src / f"spore_lang-1.2.3-py3-none-{platform}.whl").write_text(platform)
            (src / "spore_lang-1.2.3.tar.gz").write_bytes(b"sdist")
            subprocess.run(
                [
                    *RELEASE, "assemble", "--repo-root", root, "--commit", "abc",
                    "--input-dir", src, "--out-dir", dist, "--pypi-dir", pypi,
                ],
                check=True,
            )
            verify = [*RELEASE, "verify-state", "--tag", "v1.2.3", "--artifact-only", "--dist"]
            subprocess.run([*verify, dist], check=True)
            expected = {p.name: p.read_bytes() for p in src.glob("spore_lang-*")}
            self.assertEqual({p.name: p.read_bytes() for p in pypi.iterdir()}, expected)
            self.assertEqual({name: (dist / name).read_bytes() for name in expected}, expected)

            for platform, field, value in (
                ("linux-x86_64", "platform", "macos-arm64"),
                ("linux-x86_64", "asset", "spore_lang-1.2.3-py3-none-manylinux_2_17_x86_64.whl"),
                (
                    "macos-arm64", "asset",
                    "spore_lang-1.2.3-py2-none-manylinux_2_17_aarch64.musllinux_1_1_aarch64.whl",
                ),
                ("macos-arm64", "asset", "spore_lang-1.2.30-py3-none-macosx_11_0_arm64.whl"),
                (None, "asset", "spore_lang-1.2.30.tar.gz"),
            ):
                with self.subTest(value=value):
                    changed = shutil.copytree(dist, root / value)
                    path = changed / "release-manifest.json"
                    manifest = json.loads(path.read_bytes())
                    entry = next(e for e in manifest["python"] if e.get("platform") == platform)
                    if field == "asset":
                        (changed / entry[field]).rename(changed / value)
                    entry[field] = value
                    path.write_text(json.dumps(manifest))
                    sums = "".join(
                        f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n"
                        for p in sorted(changed.iterdir()) if p.name != "SHA256SUMS"
                    )
                    (changed / "SHA256SUMS").write_text(sums)
                    result = subprocess.run([*verify, changed], capture_output=True, check=False)
                    self.assertEqual(result.returncode, 1, result)
                    self.assertTrue(result.stderr.startswith(b"error:"), result)

    def test_install_script_writes_standalone_receipt(self):
        target = release_mod.host_target()
        if target is None:
            self.skipTest("unsupported host platform for install.sh")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bins, src, dist, pypi, install_dir = (
                root / "bins",
                root / "input",
                root / "dist",
                root / "pypi",
                root / "install",
            )
            bins.mkdir()
            src.mkdir()
            (root / "Cargo.toml").write_text('[workspace.package]\nversion="1.2.3"\n')
            (root / "LICENSE").write_text("MIT\n")
            (root / "README.md").write_text("# Spore\n")
            for name in release_mod.BINARIES:
                p = bins / name
                p.write_text("#!/bin/sh\necho ok\n")
                p.chmod(0o755)
            for t in release_mod.NATIVE_TARGETS:
                if t == target:
                    release_mod.pack_native(
                        repo_root=root,
                        target=t,
                        bin_dir=bins,
                        out_dir=src,
                        commit="a" * 40,
                        rustc_version="rustc 1.95.0",
                    )
                else:
                    (src / release_mod.native_archive_name("1.2.3", t)).write_bytes(b"native")
            for platform in (
                "manylinux_2_17_x86_64.musllinux_1_1_x86_64",
                "manylinux_2_17_aarch64.musllinux_1_1_aarch64",
                "macosx_11_0_arm64",
            ):
                (src / f"spore_lang-1.2.3-py3-none-{platform}.whl").write_text(platform)
            (src / "spore_lang-1.2.3.tar.gz").write_bytes(b"sdist")
            subprocess.run(
                [
                    *RELEASE, "assemble", "--repo-root", root, "--commit", "a" * 40,
                    "--input-dir", src, "--out-dir", dist, "--pypi-dir", pypi,
                ],
                check=True,
            )
            env = {
                **os.environ,
                "SPORE_INSTALL_DIR": str(install_dir),
                "SPORE_BASE_URL": f"file://{dist}",
            }
            subprocess.run(["sh", str(dist / "install.sh")], env=env, check=True)
            for name in release_mod.BINARIES:
                installed = install_dir / name
                self.assertTrue(installed.is_file() and os.access(installed, os.X_OK), name)
            receipt = json.loads((install_dir / ".spore-receipt.json").read_text(encoding="utf-8"))
            self.assertEqual(receipt["schemaVersion"], 1)
            self.assertEqual(receipt["installer"], "standalone")
            self.assertEqual(receipt["version"], "1.2.3")
            self.assertEqual(receipt["target"], target)
            self.assertEqual(receipt["repository"], release_mod.DEFAULT_REPO)
            self.assertEqual(receipt["binaries"], list(release_mod.BINARIES))


if __name__ == "__main__":
    unittest.main()
