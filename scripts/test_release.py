"""Exercise release verification offline, including self-consistent bad manifests."""

import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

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


if __name__ == "__main__":
    unittest.main()
