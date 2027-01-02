"""Exercise release verification offline, including self-consistent bad manifests."""

import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path


def load_release_module():
    path = Path(__file__).with_name("release.py")
    spec = importlib.util.spec_from_file_location("release", path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules["release"] = module
    spec.loader.exec_module(module)
    return module


release = load_release_module()

RELEASE = [sys.executable, "-I", str(Path(__file__).with_name("release.py"))]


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

    def test_pack_native_and_installer_include_cabi_sdk(self):
        target = release.host_target()
        if target is None:
            self.skipTest("host platform is not in NATIVE_TARGETS")
        repo_root = Path(__file__).resolve().parent.parent
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bin_dir = root / "bin"
            sdk_lib_dir = root / "sdk_lib"
            out_dir = root / "dist"
            dist_dir = root / "release"
            pypi_dir = root / "pypi"
            bin_dir.mkdir()
            sdk_lib_dir.mkdir()

            for name in release.BINARIES:
                p = bin_dir / name
                p.write_bytes(b"bin")
                p.chmod(0o755)
            for name in release.sdk_libraries_for_target(target):
                p = sdk_lib_dir / name
                p.write_bytes(b"lib")
                p.chmod(0o755 if name.endswith((".dylib", ".so")) else 0o644)

            archive = release.pack_native(
                repo_root=repo_root,
                target=target,
                bin_dir=bin_dir,
                sdk_lib_dir=sdk_lib_dir,
                out_dir=out_dir,
                commit="deadbeef",
                rustc_version="rustc 1.95.0",
            )
            version = release.workspace_version(repo_root)
            stem = f"spore-{version}-{target}"
            with tarfile.open(archive, "r:gz") as tar:
                members = set(tar.getnames())
                self.assertIn(f"{stem}/sdk/include/spore.h", members)
                for lib in release.sdk_libraries_for_target(target):
                    self.assertIn(f"{stem}/sdk/lib/{lib}", members)
                build_json = json.loads(
                    tar.extractfile(f"{stem}/build.json").read().decode("utf-8")
                )
                self.assertEqual(build_json["sdk"]["include"], ["sdk/include/spore.h"])

            pep440 = release.semver_to_pep440(version)
            for label, tag in (
                ("linux-x86_64", "manylinux_2_17_x86_64.musllinux_1_1_x86_64"),
                ("linux-aarch64", "manylinux_2_17_aarch64.musllinux_1_1_aarch64"),
                ("macos-arm64", "macosx_11_0_arm64"),
            ):
                (out_dir / f"spore_lang-{pep440}-py3-none-{tag}.whl").write_text(label)
            (out_dir / f"spore_lang-{pep440}.tar.gz").write_bytes(b"sdist")
            for other in release.NATIVE_TARGETS:
                if other != target:
                    (out_dir / release.native_archive_name(version, other)).write_bytes(
                        b"other-native"
                    )

            release.assemble_release(
                repo_root=repo_root,
                input_dir=out_dir,
                out_dir=dist_dir,
                pypi_dir=pypi_dir,
                commit="deadbeef",
                repo="spore-lang/spore",
            )

            install_bin = root / "installed" / "bin"
            install_env = {
                **os.environ,
                "SPORE_INSTALL_DIR": str(install_bin),
                "SPORE_BASE_URL": f"file://{dist_dir.resolve()}",
            }
            subprocess.run(["sh", str(dist_dir / "install.sh")], env=install_env, check=True)
            for name in release.BINARIES:
                self.assertTrue((install_bin / name).is_file())
            install_sdk = root / "installed" / "sdk"
            self.assertTrue((install_sdk / "include" / "spore.h").is_file())
            for lib in release.sdk_libraries_for_target(target):
                self.assertTrue((install_sdk / "lib" / lib).is_file())


if __name__ == "__main__":
    unittest.main()
