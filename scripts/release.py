#!/usr/bin/env python3
"""Release control plane for Spore.

Owns version validation, SemVer <-> PEP 440 mapping, deterministic native
archives, offline smoke checks, manifest/checksum/installer assembly,
idempotent draft-first publishing, and post-publish distribution checks.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib
import urllib.error
import urllib.request


DEFAULT_REPO = "spore-lang/spore"
PYPI_PACKAGE = "spore-lang"
PYPI_DIST_PREFIX = "spore_lang"
BINARIES = ("spore", "sp", "sporec", "spc", "sporex", "spx", "spore-lsp")
NATIVE_TARGETS = (
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "aarch64-apple-darwin",
)
WHEEL_PLATFORM_LABELS = (
    "linux-x86_64",
    "linux-aarch64",
    "macos-arm64",
)


def matches_wheel_platform(filename: str, label: str) -> bool:
    if not filename.endswith(".whl"):
        return False
    parts = filename[:-4].split("-")
    if len(parts) < 5:
        return False
    tags = parts[-1].split(".")
    if label == "linux-x86_64":
        return any(
            tag.startswith("manylinux") and tag.endswith("_x86_64") for tag in tags
        ) and any(
            tag.startswith("musllinux") and tag.endswith("_x86_64") for tag in tags
        )
    if label == "linux-aarch64":
        return any(
            tag.startswith("manylinux") and tag.endswith("_aarch64") for tag in tags
        ) and any(
            tag.startswith("musllinux") and tag.endswith("_aarch64") for tag in tags
        )
    if label == "macos-arm64":
        return any(tag.startswith("macosx") and tag.endswith("_arm64") for tag in tags)
    return False
SEMVER_RE = re.compile(
    r"^(?P<major>0|[1-9][0-9]*)\.(?P<minor>0|[1-9][0-9]*)\.(?P<patch>0|[1-9][0-9]*)"
    r"(?:-(?P<pre_kind>alpha|beta|rc)\.(?P<pre_num>0|[1-9][0-9]*))?$"
)
PRE_MAP = {"alpha": "a", "beta": "b", "rc": "rc"}


def sha256_file(path: Path) -> str:
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def semver_to_pep440(version: str) -> str:
    match = SEMVER_RE.fullmatch(version)
    if not match:
        raise ValueError(
            f"Unsupported release version {version!r}; expected MAJOR.MINOR.PATCH "
            "or MAJOR.MINOR.PATCH-(alpha|beta|rc).N"
        )
    base = f"{match['major']}.{match['minor']}.{match['patch']}"
    if match["pre_kind"] is None:
        return base
    return f"{base}{PRE_MAP[match['pre_kind']]}{match['pre_num']}"


def is_prerelease(version: str) -> bool:
    return "-" in version


def workspace_version(repo_root: Path) -> str:
    cargo_toml = repo_root / "Cargo.toml"
    with cargo_toml.open("rb") as handle:
        data = tomllib.load(handle)
    version = data.get("workspace", {}).get("package", {}).get("version")
    if not isinstance(version, str) or not version:
        raise ValueError(f"Missing [workspace.package].version in {cargo_toml}")
    semver_to_pep440(version)
    return version


def write_github_outputs(values: dict[str, str]) -> None:
    output_path = os.environ.get("GITHUB_OUTPUT")
    if not output_path:
        return
    with Path(output_path).open("a", encoding="utf-8") as handle:
        for key, value in values.items():
            handle.write(f"{key}={value}\n")


def run_cmd(
    args: list[str],
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
    input_bytes: bytes | None = None,
    capture: bool = True,
) -> subprocess.CompletedProcess[bytes]:
    result = subprocess.run(
        args,
        cwd=cwd,
        env=env,
        input=input_bytes,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.PIPE if capture else None,
        check=False,
    )
    if result.returncode != 0:
        stdout = (result.stdout or b"").decode("utf-8", errors="replace").strip()
        stderr = (result.stderr or b"").decode("utf-8", errors="replace").strip()
        detail = "\n".join(part for part in (stdout, stderr) if part)
        raise RuntimeError(
            f"Command failed ({result.returncode}): {' '.join(args)}"
            + (f"\n{detail}" if detail else "")
        )
    return result


def git_output(repo_root: Path, *args: str) -> str:
    return run_cmd(["git", *args], cwd=repo_root).stdout.decode("utf-8").strip()


def gh_output(*args: str) -> str:
    return run_cmd(["gh", *args]).stdout.decode("utf-8").strip()


def host_target() -> str | None:
    system = platform.system()
    machine = platform.machine().lower()
    if system == "Linux" and machine in ("x86_64", "amd64"):
        return "x86_64-unknown-linux-musl"
    if system == "Linux" and machine in ("aarch64", "arm64"):
        return "aarch64-unknown-linux-musl"
    if system == "Darwin" and machine in ("arm64", "aarch64"):
        return "aarch64-apple-darwin"
    return None


def native_archive_name(version: str, target: str) -> str:
    return f"spore-{version}-{target}.tar.gz"


def sdist_name(pep440: str) -> str:
    return f"{PYPI_DIST_PREFIX}-{pep440}.tar.gz"


def cmd_version(args: argparse.Namespace) -> None:
    version = workspace_version(args.repo_root)
    pep440 = semver_to_pep440(version)
    tag = f"v{version}"
    prerelease = is_prerelease(version)
    payload = {
        "version": version,
        "pep440": pep440,
        "tag": tag,
        "prerelease": prerelease,
    }
    write_github_outputs(
        {
            "version": version,
            "pep440": pep440,
            "tag": tag,
            "prerelease": str(prerelease).lower(),
        }
    )
    print(json.dumps(payload))


def verify_template_manifests(repo_root: Path) -> None:
    template_dir = repo_root / "crates" / "spore" / "src" / "exec" / "template"
    for filename in ("spore.toml", "spore.lock"):
        path = template_dir / filename
        if not path.is_file():
            raise ValueError(f"Missing template file: {path}")
        with path.open("rb") as handle:
            tomllib.load(handle)


def cmd_verify_tag(args: argparse.Namespace) -> None:
    repo_root: Path = args.repo_root
    version = workspace_version(repo_root)
    expected_tag = f"v{version}"
    if args.tag != expected_tag:
        raise ValueError(
            f"Release tag {args.tag!r} does not match Cargo.toml version {version!r} "
            f"(expected {expected_tag!r})"
        )
    head = git_output(repo_root, "rev-parse", "HEAD")
    if args.expected_sha and head != args.expected_sha:
        raise ValueError(f"HEAD {head} does not match expected commit {args.expected_sha}")
    tag_ref = f"refs/tags/{args.tag}"
    tag_object = git_output(repo_root, "rev-parse", tag_ref)
    tag_commit = git_output(repo_root, "rev-parse", f"{tag_ref}^{{commit}}")
    if tag_commit != head:
        raise ValueError(
            f"Tag {args.tag} points to commit {tag_commit}, expected HEAD {head}"
        )
    if args.check_main_ancestry:
        run_cmd(
            ["git", "merge-base", "--is-ancestor", head, args.main_ref],
            cwd=repo_root,
        )
    verify_template_manifests(repo_root)
    write_github_outputs(
        {
            "version": version,
            "pep440": semver_to_pep440(version),
            "tag": expected_tag,
            "prerelease": str(is_prerelease(version)).lower(),
            "commit": head,
            "tag_object": tag_object,
        }
    )
    print(
        json.dumps(
            {
                "tag": expected_tag,
                "version": version,
                "commit": head,
                "tagObject": tag_object,
            }
        )
    )


def _add_tar_bytes(
    archive: tarfile.TarFile, arcname: str, data: bytes, mode: int
) -> None:
    info = tarfile.TarInfo(name=arcname)
    info.size = len(data)
    info.mode = mode
    info.mtime = 0
    info.uid = 0
    info.gid = 0
    info.uname = ""
    info.gname = ""
    archive.addfile(info, io.BytesIO(data))


def pack_native(
    *,
    repo_root: Path,
    target: str,
    bin_dir: Path,
    out_dir: Path,
    commit: str,
    rustc_version: str,
) -> Path:
    if target not in NATIVE_TARGETS:
        raise ValueError(f"Unsupported native target {target!r}")
    version = workspace_version(repo_root)
    pep440 = semver_to_pep440(version)
    stem = f"spore-{version}-{target}"
    archive_path = out_dir / native_archive_name(version, target)
    out_dir.mkdir(parents=True, exist_ok=True)

    missing = [name for name in BINARIES if not (bin_dir / name).is_file()]
    if missing:
        raise ValueError(f"Missing binaries in {bin_dir}: {', '.join(missing)}")

    build_meta = (
        json.dumps(
            {
                "schemaVersion": 1,
                "version": version,
                "pep440Version": pep440,
                "target": target,
                "commit": commit,
                "rustc": rustc_version,
                "binaries": list(BINARIES),
            },
            indent=2,
            sort_keys=True,
        )
        + "\n"
    ).encode("utf-8")

    with tempfile.NamedTemporaryFile(
        dir=out_dir, prefix=f".{stem}.", suffix=".tar.gz", delete=False
    ) as tmp:
        tmp_path = Path(tmp.name)
    try:
        with tarfile.open(tmp_path, mode="w:gz", format=tarfile.PAX_FORMAT) as archive:
            for name in BINARIES:
                _add_tar_bytes(
                    archive,
                    f"{stem}/bin/{name}",
                    (bin_dir / name).read_bytes(),
                    0o755,
                )
            for doc in ("LICENSE", "README.md"):
                _add_tar_bytes(
                    archive,
                    f"{stem}/{doc}",
                    (repo_root / doc).read_bytes(),
                    0o644,
                )
            _add_tar_bytes(archive, f"{stem}/build.json", build_meta, 0o644)
        tmp_path.replace(archive_path)
    except Exception:
        tmp_path.unlink(missing_ok=True)
        raise
    return archive_path


def cmd_pack_native(args: argparse.Namespace) -> None:
    archive = pack_native(
        repo_root=args.repo_root,
        target=args.target,
        bin_dir=args.bin_dir,
        out_dir=args.out_dir,
        commit=args.commit,
        rustc_version=args.rustc_version,
    )
    print(
        json.dumps(
            {
                "archive": str(archive),
                "size": archive.stat().st_size,
                "sha256": sha256_file(archive),
            }
        )
    )


def _lsp_frame(message: dict) -> bytes:
    body = json.dumps(message).encode("utf-8")
    return f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body


def smoke_lsp(lsp_bin: Path, expected_version: str | None = None) -> None:
    help_out = run_cmd([str(lsp_bin), "--help"]).stdout.decode("utf-8")
    if "Usage: spore-lsp" not in help_out:
        raise RuntimeError(f"Unexpected spore-lsp --help output:\n{help_out}")

    version_out = run_cmd([str(lsp_bin), "--version"]).stdout.decode("utf-8").strip()
    if expected_version and expected_version not in version_out:
        raise RuntimeError(
            f"Unexpected spore-lsp --version output {version_out!r}; "
            f"expected {expected_version!r}"
        )

    payload = b"".join(
        [
            _lsp_frame(
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {"processId": None, "rootUri": None, "capabilities": {}},
                }
            ),
            _lsp_frame({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
            _lsp_frame({"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": None}),
            _lsp_frame({"jsonrpc": "2.0", "method": "exit", "params": None}),
        ]
    )
    result = run_cmd([str(lsp_bin)], input_bytes=payload)
    output = result.stdout.decode("utf-8", errors="replace")
    if '"capabilities"' not in output:
        raise RuntimeError(f"spore-lsp initialize response missing capabilities:\n{output}")


def smoke_bin_dir(
    bin_dir: Path,
    repo_root: Path,
    expected_version: str | None,
    *,
    check_scaffold: bool,
) -> None:
    for name in BINARIES:
        binary = bin_dir / name
        if not binary.is_file() or not os.access(binary, os.X_OK):
            raise ValueError(f"Missing executable binary: {binary}")

    spore = bin_dir / "spore"
    sp = bin_dir / "sp"
    sporec = bin_dir / "sporec"
    spc = bin_dir / "spc"
    sporex = bin_dir / "sporex"
    spx = bin_dir / "spx"
    lsp = bin_dir / "spore-lsp"

    version_out = run_cmd([str(spore), "--version"]).stdout.decode("utf-8").strip()
    if expected_version and expected_version not in version_out:
        raise RuntimeError(
            f"Unexpected spore --version output {version_out!r}; expected {expected_version!r}"
        )

    examples = repo_root / "examples"
    run_cmd([str(sp), "c", str(examples / "algebra.sp")])
    if run_cmd([str(spore), "run", str(examples / "algebra.sp")]).stdout.strip() != b"41":
        raise RuntimeError("spore run examples/algebra.sp did not output 41")
    for compiler in (sporec, spc):
        if run_cmd([str(compiler), "run", str(examples / "algebra.sp")]).stdout.strip() != b"41":
            raise RuntimeError(f"{compiler.name} run examples/algebra.sp did not output 41")
    for runner in (sporex, spx):
        if (
            run_cmd([str(runner), str(examples / "platform"), "--help"]).stdout.strip()
            != b"--help"
        ):
            raise RuntimeError(f"{runner.name} examples/platform --help failed")

    doc_out = run_cmd([str(spore), "doc", "List.fold_left_append"]).stdout.decode("utf-8")
    if "fold_left_append" not in doc_out:
        raise RuntimeError("spore doc List.fold_left_append did not render symbol")

    with tempfile.TemporaryDirectory() as tmp:
        tmp_path = Path(tmp)
        built = tmp_path / "algebra"
        run_cmd([str(spore), "build", str(examples / "algebra.sp"), "-o", str(built)])
        out = run_cmd([str(built)], env={"PATH": ""}).stdout.strip()
        if out != b"41":
            raise RuntimeError(f"Built algebra binary returned {out!r}, expected b'41'")

        if check_scaffold:
            app_dir = tmp_path / "smoke-app"
            run_cmd([str(spore), "new", str(app_dir)])
            run_cmd([str(spore), "fetch", str(app_dir)])
            run_cmd([str(spore), "check", str(app_dir)])
            run_cmd([str(spore), "test", str(app_dir)])
            hello = tmp_path / "hello"
            run_cmd([str(spore), "build", str(app_dir), "-o", str(hello)])
            hello_out = run_cmd([str(hello)], env={"PATH": ""}).stdout.decode("utf-8").strip()
            if hello_out != "Hello, Spore!":
                raise RuntimeError(f"Built scaffold binary returned {hello_out!r}")

    smoke_lsp(lsp, expected_version)


def cmd_smoke_native(args: argparse.Namespace) -> None:
    if args.archive:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            with tarfile.open(args.archive, mode="r:gz") as archive:
                archive.extractall(tmp_path, filter="data")
            roots = [p for p in tmp_path.iterdir() if p.is_dir()]
            if len(roots) != 1:
                raise ValueError(f"Expected single top-level directory in {args.archive}")
            root = roots[0]
            build_json = json.loads((root / "build.json").read_text(encoding="utf-8"))
            if build_json.get("binaries") != list(BINARIES):
                raise ValueError(f"Unexpected binaries list in build.json: {build_json}")
            for doc in ("LICENSE", "README.md"):
                if not (root / doc).is_file():
                    raise ValueError(f"Archive missing {doc}")
            expected_version = args.expected_version or build_json.get("version")
            smoke_bin_dir(
                root / "bin",
                args.repo_root,
                expected_version,
                check_scaffold=args.check_scaffold,
            )
    elif args.bin_dir:
        smoke_bin_dir(
            args.bin_dir,
            args.repo_root,
            args.expected_version,
            check_scaffold=args.check_scaffold,
        )
    else:
        raise ValueError("Specify either --archive or --bin-dir")
    print("smoke-native ok")


def verify_sdist_metadata(dist_path: Path, expected_prefix: str) -> None:
    with tarfile.open(dist_path, "r:*") as tar:
        members = {name.lstrip("./") for name in tar.getnames()}
        pkg_info_path = f"{expected_prefix}/PKG-INFO"
        if pkg_info_path not in members:
            raise ValueError(f"sdist {dist_path.name!r} is missing {pkg_info_path}")
        pkg_info_file = tar.extractfile(pkg_info_path)
        if pkg_info_file is None:
            raise ValueError(f"Could not read {pkg_info_path} from {dist_path.name!r}")
        pkg_info = pkg_info_file.read().decode("utf-8")
    license_files: list[str] = []
    for line in pkg_info.splitlines():
        if not line.strip():
            break
        if line.startswith("License-File:"):
            license_files.append(line.split(":", 1)[1].strip())
    for rel in license_files:
        expected_member = f"{expected_prefix}/{rel}"
        if expected_member not in members:
            raise ValueError(
                f"sdist {dist_path.name!r} declares License-File {rel!r}, "
                f"but {expected_member!r} is missing from the archive"
            )


def cmd_smoke_python(args: argparse.Namespace) -> None:
    dist_path = args.dist.resolve()
    version = workspace_version(args.repo_root)
    pep440 = semver_to_pep440(version)
    expected_prefix = f"{PYPI_DIST_PREFIX}-{pep440}"
    if not dist_path.name.startswith(expected_prefix):
        raise ValueError(
            f"Distribution {dist_path.name!r} does not start with {expected_prefix!r}"
        )
    if args.is_sdist:
        verify_sdist_metadata(dist_path, expected_prefix)

    def uv_tool(tool: str, tool_args: list[str]) -> subprocess.CompletedProcess[bytes]:
        cmd = ["uv", "tool", "run"]
        if not args.is_sdist:
            cmd.append("--no-build")
        cmd.extend(["--from", str(dist_path), tool, *tool_args])
        return run_cmd(cmd)

    version_out = uv_tool("spore", ["--version"]).stdout.decode("utf-8").strip()
    if version not in version_out:
        raise RuntimeError(f"Unexpected wheel spore --version: {version_out!r}")

    examples = args.repo_root / "examples"
    uv_tool("sp", ["c", str(examples / "algebra.sp")])
    if uv_tool("spore", ["run", str(examples / "algebra.sp")]).stdout.strip() != b"41":
        raise RuntimeError("Python dist spore run examples/algebra.sp failed")
    for compiler in ("sporec", "spc"):
        if uv_tool(compiler, ["run", str(examples / "algebra.sp")]).stdout.strip() != b"41":
            raise RuntimeError(f"Python dist {compiler} run examples/algebra.sp failed")
    for runner in ("sporex", "spx"):
        if (
            uv_tool(runner, [str(examples / "platform"), "--help"]).stdout.strip()
            != b"--help"
        ):
            raise RuntimeError(f"Python dist {runner} examples/platform --help failed")
    uv_tool("spore", ["check", str(examples / "platform" / "spore.toml")])
    if (
        uv_tool(
            "spore", ["run", str(examples / "platform" / "spore.toml"), "--", "hello"]
        ).stdout.strip()
        != b"hello"
    ):
        raise RuntimeError("Python dist spore run platform failed")

    if not args.is_sdist and args.check_scaffold:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            app_dir = tmp_path / "package-smoke"
            uv_tool("spore", ["new", str(app_dir)])
            uv_tool("spore", ["fetch", str(app_dir)])
            uv_tool("spore", ["check", str(app_dir)])
            uv_tool("spore", ["test", str(app_dir)])
            hello = tmp_path / "hello"
            uv_tool("spore", ["build", str(app_dir), "-o", str(hello)])
            if run_cmd([str(hello)], env={"PATH": ""}).stdout.decode("utf-8").strip() != "Hello, Spore!":
                raise RuntimeError("Built scaffold binary from wheel failed")
    print("smoke-python ok")


def render_install_script(
    *,
    version: str,
    repo: str,
    native_entries: list[dict[str, object]],
) -> str:
    tag = f"v{version}"
    cases: list[str] = []
    for entry in native_entries:
        target = entry["target"]
        asset = entry["asset"]
        digest = entry["sha256"]
        if target == "x86_64-unknown-linux-musl":
            pattern = "Linux:x86_64|Linux:amd64"
        elif target == "aarch64-unknown-linux-musl":
            pattern = "Linux:aarch64|Linux:arm64"
        elif target == "aarch64-apple-darwin":
            pattern = "Darwin:arm64|Darwin:aarch64"
        else:
            raise ValueError(f"Unhandled target {target!r}")
        cases.append(
            f"  {pattern})\n"
            f"    TARGET='{target}'\n"
            f"    ASSET='{asset}'\n"
            f"    SHA256='{digest}'\n"
            f"    ;;"
        )
    case_block = "\n".join(cases)
    bins_list = " ".join(BINARIES)
    return f"""#!/bin/sh
set -eu

VERSION='{version}'
TAG='{tag}'
REPO='{repo}'
INSTALL_DIR="${{SPORE_INSTALL_DIR:-$HOME/.local/bin}}"
BASE_URL="${{SPORE_BASE_URL:-https://github.com/$REPO/releases/download/$TAG}}"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS:$ARCH" in
{case_block}
  *)
    printf 'Unsupported platform for Spore %s: %s %s\\n' "$VERSION" "$OS" "$ARCH" >&2
    exit 1
    ;;
esac

verify_sha256() {{
  file="$1"
  expected="$2"
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$file" | awk '{{print $1}}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$file" | awk '{{print $1}}')"
  else
    printf 'Missing sha256sum or shasum to verify %s\\n' "$file" >&2
    exit 1
  fi
  if [ "$actual" != "$expected" ]; then
    printf 'SHA-256 mismatch for %s: expected %s, got %s\\n' "$ASSET" "$expected" "$actual" >&2
    exit 1
  fi
}}

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT HUP INT TERM

ARCHIVE="$TMP_DIR/$ASSET"
case "$BASE_URL" in
  file://*)
    SRC_DIR="${{BASE_URL#file://}}"
    cp "$SRC_DIR/$ASSET" "$ARCHIVE"
    ;;
  *)
    curl -fsSL --proto '=https' --tlsv1.2 "$BASE_URL/$ASSET" -o "$ARCHIVE"
    ;;
esac

verify_sha256 "$ARCHIVE" "$SHA256"

UNPACK_DIR="$TMP_DIR/unpack"
mkdir -p "$UNPACK_DIR" "$INSTALL_DIR"
tar -xzf "$ARCHIVE" -C "$UNPACK_DIR"

SRC_BIN="$UNPACK_DIR/spore-$VERSION-$TARGET/bin"
for bin in {bins_list}; do
  if [ ! -f "$SRC_BIN/$bin" ]; then
    printf 'Archive %s is missing expected binary %s\\n' "$ASSET" "$bin" >&2
    exit 1
  fi
  cp "$SRC_BIN/$bin" "$INSTALL_DIR/$bin.tmp.$$"
  chmod 0755 "$INSTALL_DIR/$bin.tmp.$$"
  mv -f "$INSTALL_DIR/$bin.tmp.$$" "$INSTALL_DIR/$bin"
done

printf 'Installed Spore %s (%s) to %s\\n' "$VERSION" "$TARGET" "$INSTALL_DIR"
case ":${{PATH:-}}:" in
  *":$INSTALL_DIR:"*) ;;
  *)
    printf 'Add %s to your PATH to run spore, sp, spx, spc and spore-lsp.\\n' "$INSTALL_DIR"
    ;;
esac
"""


def parse_checksums(text: str) -> dict[str, str]:
    entries: dict[str, str] = {}
    for line in text.splitlines():
        if not line:
            continue
        match = re.fullmatch(r"([0-9a-f]{64})  (.+)", line)
        if not match:
            raise ValueError(f"Invalid SHA256SUMS line: {line!r}")
        digest, name = match.group(1), match.group(2)
        if name in entries:
            raise ValueError(f"Duplicate SHA256SUMS entry for {name!r}")
        entries[name] = digest
    return entries


def verify_local_release(
    dist_dir: Path,
    *,
    expected_tag: str,
    expected_commit: str | None = None,
    expected_repo: str | None = None,
) -> dict:
    manifest_path = dist_dir / "release-manifest.json"
    sums_path = dist_dir / "SHA256SUMS"
    installer_path = dist_dir / "install.sh"
    for required in (manifest_path, sums_path, installer_path):
        if not required.is_file():
            raise ValueError(f"Missing release file: {required}")

    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("schemaVersion") != 1:
        raise ValueError(f"Unsupported manifest schemaVersion: {manifest.get('schemaVersion')}")

    version = manifest["version"]
    pep440 = semver_to_pep440(version)
    if manifest["pep440Version"] != pep440:
        raise ValueError(
            f"Manifest pep440Version {manifest['pep440Version']!r} != {pep440!r}"
        )
    if manifest["tag"] != expected_tag or expected_tag != f"v{version}":
        raise ValueError(
            f"Manifest tag {manifest['tag']!r} does not match expected {expected_tag!r}"
        )
    if manifest["prerelease"] is not is_prerelease(version):
        raise ValueError("Manifest prerelease flag disagrees with version")
    if expected_commit and manifest["gitSha"] != expected_commit:
        raise ValueError(
            f"Manifest gitSha {manifest['gitSha']!r} != expected {expected_commit!r}"
        )
    if expected_repo and manifest["repository"] != expected_repo:
        raise ValueError(
            f"Manifest repository {manifest['repository']!r} != expected {expected_repo!r}"
        )

    native_entries = manifest["native"]
    if [e["target"] for e in native_entries] != list(NATIVE_TARGETS):
        raise ValueError("Manifest native targets do not match expected target matrix")
    for entry in native_entries:
        expected_name = native_archive_name(version, entry["target"])
        if entry["asset"] != expected_name:
            raise ValueError(f"Unexpected native asset {entry['asset']!r}, expected {expected_name!r}")
        _verify_manifest_file(dist_dir, entry)

    python_entries = manifest["python"]
    wheels = [e for e in python_entries if e["kind"] == "wheel"]
    sdists = [e for e in python_entries if e["kind"] == "sdist"]
    if len(wheels) != len(WHEEL_PLATFORM_LABELS) or len(sdists) != 1:
        raise ValueError(
            f"Expected {len(WHEEL_PLATFORM_LABELS)} wheels and 1 sdist, "
            f"found {len(wheels)} wheels and {len(sdists)} sdists"
        )
    for entry in python_entries:
        if not entry["asset"].startswith(f"{PYPI_DIST_PREFIX}-{pep440}"):
            raise ValueError(f"Python asset {entry['asset']!r} version mismatch for {pep440!r}")
        _verify_manifest_file(dist_dir, entry)

    installer_entry = manifest["installer"]
    if installer_entry["asset"] != "install.sh":
        raise ValueError(f"Unexpected installer asset {installer_entry['asset']!r}")
    _verify_manifest_file(dist_dir, installer_entry)

    installer_text = installer_path.read_text(encoding="utf-8")
    if f"VERSION='{version}'" not in installer_text or f"TAG='{expected_tag}'" not in installer_text:
        raise ValueError("install.sh does not pin the exact release version/tag")
    for entry in native_entries:
        if f"ASSET='{entry['asset']}'" not in installer_text or f"SHA256='{entry['sha256']}'" not in installer_text:
            raise ValueError(f"install.sh does not pin {entry['asset']} and its SHA-256")

    checksums = parse_checksums(sums_path.read_text(encoding="utf-8"))
    actual_files = sorted(p.name for p in dist_dir.iterdir() if p.is_file() and p.name != "SHA256SUMS")
    if sorted(checksums) != actual_files:
        raise ValueError(
            f"SHA256SUMS file list mismatch: {sorted(checksums)} != {actual_files}"
        )
    expected_assets = sorted(
        [e["asset"] for e in native_entries]
        + [e["asset"] for e in python_entries]
        + ["install.sh", "release-manifest.json"]
    )
    if actual_files != expected_assets:
        raise ValueError(
            f"Unexpected files in release directory: {actual_files} != {expected_assets}"
        )
    for name in actual_files:
        actual_sha = sha256_file(dist_dir / name)
        if checksums[name] != actual_sha:
            raise ValueError(
                f"SHA256SUMS mismatch for {name}: {checksums[name]} != {actual_sha}"
            )
    return manifest


def _verify_manifest_file(dist_dir: Path, entry: dict) -> None:
    path = dist_dir / entry["asset"]
    if not path.is_file():
        raise ValueError(f"Missing artifact {path}")
    size = path.stat().st_size
    if size <= 0 or size != entry["size"]:
        raise ValueError(f"Size mismatch for {path.name}: {size} != {entry['size']}")
    digest = sha256_file(path)
    if digest != entry["sha256"]:
        raise ValueError(f"SHA-256 mismatch for {path.name}: {digest} != {entry['sha256']}")


def assemble_release(
    *,
    repo_root: Path,
    input_dir: Path,
    out_dir: Path,
    pypi_dir: Path | None,
    commit: str,
    repo: str,
) -> dict:
    version = workspace_version(repo_root)
    pep440 = semver_to_pep440(version)
    tag = f"v{version}"
    prerelease = is_prerelease(version)

    files_by_name: dict[str, Path] = {}
    for candidate in sorted(input_dir.rglob("*")):
        if not candidate.is_file():
            continue
        if candidate.name in files_by_name:
            raise ValueError(f"Duplicate input artifact {candidate.name!r}")
        files_by_name[candidate.name] = candidate

    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True)
    if pypi_dir is not None:
        if pypi_dir.exists():
            shutil.rmtree(pypi_dir)
        pypi_dir.mkdir(parents=True)

    native_entries: list[dict[str, object]] = []
    for target in NATIVE_TARGETS:
        name = native_archive_name(version, target)
        src = files_by_name.pop(name, None)
        if src is None:
            raise ValueError(f"Missing native archive {name!r} in {input_dir}")
        dst = out_dir / name
        shutil.copy2(src, dst)
        native_entries.append(
            {
                "target": target,
                "asset": name,
                "size": dst.stat().st_size,
                "sha256": sha256_file(dst),
            }
        )

    python_entries: list[dict[str, object]] = []
    wheel_names = [n for n in sorted(files_by_name) if n.endswith(".whl")]
    for label in WHEEL_PLATFORM_LABELS:
        matches = [
            n
            for n in wheel_names
            if n.startswith(f"{PYPI_DIST_PREFIX}-{pep440}-")
            and matches_wheel_platform(n, label)
        ]
        if len(matches) != 1:
            raise ValueError(
                f"Expected exactly 1 wheel for {label} ({pep440}), found {matches}"
            )
        name = matches[0]
        src = files_by_name.pop(name)
        dst = out_dir / name
        shutil.copy2(src, dst)
        if pypi_dir is not None:
            shutil.copy2(src, pypi_dir / name)
        python_entries.append(
            {
                "kind": "wheel",
                "platform": label,
                "asset": name,
                "size": dst.stat().st_size,
                "sha256": sha256_file(dst),
            }
        )

    sdist = sdist_name(pep440)
    sdist_src = files_by_name.pop(sdist, None)
    if sdist_src is None:
        raise ValueError(f"Missing sdist {sdist!r} in {input_dir}")
    sdist_dst = out_dir / sdist
    shutil.copy2(sdist_src, sdist_dst)
    if pypi_dir is not None:
        shutil.copy2(sdist_src, pypi_dir / sdist)
    python_entries.append(
        {
            "kind": "sdist",
            "asset": sdist,
            "size": sdist_dst.stat().st_size,
            "sha256": sha256_file(sdist_dst),
        }
    )

    if files_by_name:
        raise ValueError(
            f"Unexpected extra artifacts in {input_dir}: {', '.join(sorted(files_by_name))}"
        )

    installer_text = render_install_script(
        version=version, repo=repo, native_entries=native_entries
    )
    installer_path = out_dir / "install.sh"
    installer_path.write_text(installer_text, encoding="utf-8", newline="\n")
    installer_path.chmod(0o755)

    manifest = {
        "schemaVersion": 1,
        "repository": repo,
        "version": version,
        "pep440Version": pep440,
        "tag": tag,
        "prerelease": prerelease,
        "gitSha": commit,
        "native": native_entries,
        "python": python_entries,
        "installer": {
            "asset": "install.sh",
            "size": installer_path.stat().st_size,
            "sha256": sha256_file(installer_path),
        },
    }
    manifest_path = out_dir / "release-manifest.json"
    manifest_path.write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )

    sum_lines = [
        f"{sha256_file(out_dir / name)}  {name}\n"
        for name in sorted(p.name for p in out_dir.iterdir() if p.is_file())
    ]
    (out_dir / "SHA256SUMS").write_text("".join(sum_lines), encoding="utf-8")

    return verify_local_release(
        out_dir, expected_tag=tag, expected_commit=commit, expected_repo=repo
    )


def cmd_assemble(args: argparse.Namespace) -> None:
    manifest = assemble_release(
        repo_root=args.repo_root,
        input_dir=args.input_dir,
        out_dir=args.out_dir,
        pypi_dir=args.pypi_dir,
        commit=args.commit,
        repo=args.repo,
    )
    if args.test_install:
        target = host_target()
        if target in NATIVE_TARGETS:
            with tempfile.TemporaryDirectory() as tmp:
                install_dir = Path(tmp) / "bin"
                env = os.environ.copy()
                env["SPORE_BASE_URL"] = f"file://{args.out_dir.resolve()}"
                env["SPORE_INSTALL_DIR"] = str(install_dir)
                run_cmd(["sh", str(args.out_dir / "install.sh")], env=env)
                smoke_bin_dir(
                    install_dir,
                    args.repo_root,
                    manifest["version"],
                    check_scaffold=False,
                )
    print(json.dumps({"tag": manifest["tag"], "assets": len(manifest["native"]) + len(manifest["python"]) + 2}))


def fetch_pypi_release(package: str, pep440: str) -> dict | None:
    url = f"https://pypi.org/pypi/{package}/{pep440}/json"
    req = urllib.request.Request(url, headers={"Accept": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=30) as response:
            return json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as err:
        if err.code == 404:
            return None
        raise RuntimeError(f"PyPI API returned HTTP {err.code} for {url}") from err


def check_pypi_state(manifest: dict, fetcher=fetch_pypi_release) -> bool:
    data = fetcher(PYPI_PACKAGE, manifest["pep440Version"])
    if data is None:
        return False
    remote_files = {
        entry["filename"]: entry.get("digests", {}).get("sha256")
        for entry in data.get("urls", [])
    }
    all_present = True
    for item in manifest["python"]:
        name = item["asset"]
        expected_sha = item["sha256"]
        if name in remote_files:
            if remote_files[name] != expected_sha:
                raise ValueError(
                    f"Published PyPI file {name} digest mismatch: "
                    f"{remote_files[name]} != {expected_sha}"
                )
        else:
            all_present = False
    return all_present


def verify_remote_tag(repo: str, tag: str, expected_object: str, gh=gh_output) -> None:
    actual = gh("api", f"repos/{repo}/git/ref/tags/{tag}", "--jq", ".object.sha")
    if actual != expected_object:
        raise ValueError(
            f"Remote tag {tag} changed during release: {actual} != {expected_object}"
        )


def current_github_release(repo: str, tag: str, gh=gh_output) -> dict | None:
    rows = gh(
        "api",
        "--paginate",
        f"repos/{repo}/releases?per_page=100",
        "--jq",
        f".[] | select(.tag_name == {json.dumps(tag)}) | .id",
    )
    if not rows:
        return None
    if not rows.isdecimal():
        raise ValueError(f"Multiple GitHub releases claim tag {tag}: {rows!r}")
    return json.loads(gh("api", f"repos/{repo}/releases/{rows}"))


def has_published_github_release(repo: str, gh=gh_output) -> bool:
    rows = gh(
        "api",
        "--paginate",
        f"repos/{repo}/releases?per_page=100",
        "--jq",
        ".[] | select(.draft == false) | .id",
    )
    return bool(rows.strip())


def wait_for_github_release(
    repo: str,
    tag: str,
    *,
    predicate=None,
    attempts: int = 8,
    delay_seconds: float = 2.0,
    gh=gh_output,
) -> dict | None:
    release: dict | None = None
    for attempt in range(attempts):
        release = current_github_release(repo, tag, gh=gh)
        if release is not None and (predicate is None or predicate(release)):
            return release
        if attempt + 1 < attempts:
            time.sleep(delay_seconds)
    return release


def expected_release_digests(dist_dir: Path) -> dict[str, str]:
    digests = {
        name: f"sha256:{digest}"
        for name, digest in parse_checksums(
            (dist_dir / "SHA256SUMS").read_text(encoding="utf-8")
        ).items()
    }
    digests["SHA256SUMS"] = f"sha256:{sha256_file(dist_dir / 'SHA256SUMS')}"
    return digests


def missing_github_assets(release: dict, expected: dict[str, str]) -> list[str]:
    remote = {asset["name"]: asset.get("digest") for asset in release.get("assets", [])}
    for name, digest in expected.items():
        if name in remote:
            if remote[name] != digest:
                raise ValueError(
                    f"Existing GitHub release asset {name} differs from verified artifact: "
                    f"{remote[name]} != {digest}"
                )
    return [name for name in sorted(expected) if name not in remote]


def verify_state(
    *,
    dist_dir: Path,
    tag: str,
    commit: str | None,
    tag_object: str | None,
    repo: str,
    artifact_only: bool,
    pypi_fetcher=fetch_pypi_release,
    gh=gh_output,
) -> dict[str, object]:
    manifest = verify_local_release(
        dist_dir, expected_tag=tag, expected_commit=commit, expected_repo=repo
    )
    if artifact_only:
        return {"tag": tag, "artifactOnly": True}
    if tag_object:
        verify_remote_tag(repo, tag, tag_object, gh=gh)

    pypi_published = check_pypi_state(manifest, fetcher=pypi_fetcher)
    release = current_github_release(repo, tag, gh=gh)
    github_published = release is not None and release.get("draft") is False
    if github_published and not pypi_published:
        raise ValueError(
            f"GitHub Release {tag} is already published, but PyPI is missing artifacts"
        )
    if github_published:
        if release.get("prerelease") is not manifest["prerelease"]:
            raise ValueError(
                f"GitHub Release {tag} prerelease flag disagrees with {manifest['version']}"
            )
        missing = missing_github_assets(release, expected_release_digests(dist_dir))
        if missing:
            raise ValueError(
                f"Published GitHub Release {tag} is missing verified assets: {', '.join(missing)}"
            )
    return {
        "tag": tag,
        "pypiPublished": pypi_published,
        "githubReleaseExists": release is not None,
        "githubPublished": github_published,
    }


def cmd_verify_state(args: argparse.Namespace) -> None:
    state = verify_state(
        dist_dir=args.dist,
        tag=args.tag,
        commit=args.commit,
        tag_object=args.tag_object,
        repo=args.repo,
        artifact_only=args.artifact_only,
    )
    if not args.artifact_only:
        write_github_outputs(
            {
                "pypi_published": str(state["pypiPublished"]).lower(),
                "github_release_exists": str(state["githubReleaseExists"]).lower(),
                "github_published": str(state["githubPublished"]).lower(),
            }
        )
    print(json.dumps(state))


def stage_or_publish_github(
    *,
    dist_dir: Path,
    tag: str,
    commit: str,
    tag_object: str,
    repo: str,
    publish: bool,
    gh=gh_output,
) -> dict:
    manifest = verify_local_release(
        dist_dir, expected_tag=tag, expected_commit=commit, expected_repo=repo
    )
    prerelease = bool(manifest["prerelease"])
    prerelease_arg = f"--prerelease={str(prerelease).lower()}"
    latest_arg = f"--latest={str(not prerelease).lower()}"
    expected = expected_release_digests(dist_dir)

    verify_remote_tag(repo, tag, tag_object, gh=gh)
    release = current_github_release(repo, tag, gh=gh)

    if release is None and not publish:
        install_url = f"https://github.com/{repo}/releases/download/{tag}/install.sh"
        header = (
            f"Install native binaries (`spore`, `sp`, `spx`, `spc`, `spore-lsp`):\n\n"
            f"```sh\n"
            f"curl -fsSL {install_url} | sh\n"
            f"```\n\n"
            f"Or install via `uv` (`spore-lang=={manifest['pep440Version']}`):\n\n"
            f"```sh\n"
            f"uv tool install 'spore-lang=={manifest['pep440Version']}'\n"
            f"```\n\n"
            f"Verify downloads with `SHA256SUMS` or `gh attestation verify`.\n"
        )
        with tempfile.TemporaryDirectory() as tmp:
            notes_path = Path(tmp) / "notes.md"
            notes_path.write_text(header, encoding="utf-8")
            create_args = [
                "release",
                "create",
                tag,
                "--repo",
                repo,
                "--verify-tag",
                "--target",
                commit,
                "--draft",
                prerelease_arg,
                "--title",
                f"Spore {tag}",
                "--notes-file",
                str(notes_path),
            ]
            if has_published_github_release(repo, gh=gh):
                create_args.append("--generate-notes")
            gh(*create_args)
        release = wait_for_github_release(repo, tag, gh=gh)

    if release is None:
        raise ValueError(f"No GitHub release draft found for {tag}")

    missing = missing_github_assets(release, expected)
    if missing and release.get("draft") and not publish:
        gh(
            "release",
            "upload",
            tag,
            "--repo",
            repo,
            *(str(dist_dir / name) for name in missing),
        )
        release = wait_for_github_release(
            repo,
            tag,
            predicate=lambda r: not missing_github_assets(r, expected),
            gh=gh,
        )
        if release is None:
            raise ValueError(f"Release {tag} disappeared during asset upload")
        missing = missing_github_assets(release, expected)

    if missing:
        raise ValueError(f"Release {tag} is missing verified assets: {', '.join(missing)}")

    verify_remote_tag(repo, tag, tag_object, gh=gh)
    if publish and release.get("draft"):
        gh(
            "release",
            "edit",
            tag,
            "--repo",
            repo,
            "--verify-tag",
            "--draft=false",
            prerelease_arg,
            latest_arg,
        )
        release = wait_for_github_release(
            repo,
            tag,
            predicate=lambda r: (
                r.get("draft") is False and not missing_github_assets(r, expected)
            ),
            gh=gh,
        )
        if (
            release is None
            or release.get("draft")
            or missing_github_assets(release, expected)
        ):
            raise ValueError(f"GitHub did not publish verified assets for {tag}")

    if release.get("prerelease") is not prerelease:
        raise ValueError(f"GitHub release prerelease flag does not match {tag}")

    return release


def cmd_stage_draft(args: argparse.Namespace) -> None:
    release = stage_or_publish_github(
        dist_dir=args.dist,
        tag=args.tag,
        commit=args.commit,
        tag_object=args.tag_object,
        repo=args.repo,
        publish=False,
    )
    print(json.dumps({"tag": args.tag, "draft": release.get("draft"), "url": release.get("html_url")}))


def cmd_publish_github(args: argparse.Namespace) -> None:
    release = stage_or_publish_github(
        dist_dir=args.dist,
        tag=args.tag,
        commit=args.commit,
        tag_object=args.tag_object,
        repo=args.repo,
        publish=True,
    )
    print(json.dumps({"tag": args.tag, "draft": release.get("draft"), "url": release.get("html_url")}))


def cmd_verify_distribution(args: argparse.Namespace) -> None:
    version = args.tag.removeprefix("v")
    pep440 = semver_to_pep440(version)
    archive = native_archive_name(version, args.target)

    with tempfile.TemporaryDirectory() as tmp:
        tmp_path = Path(tmp)
        download_dir = tmp_path / "download"
        download_dir.mkdir()
        run_cmd(
            [
                "gh",
                "release",
                "download",
                args.tag,
                "--repo",
                args.repo,
                "--dir",
                str(download_dir),
                "--pattern",
                archive,
                "--pattern",
                "SHA256SUMS",
                "--pattern",
                "install.sh",
            ]
        )
        checksums = parse_checksums(
            (download_dir / "SHA256SUMS").read_text(encoding="utf-8")
        )
        for name in (archive, "install.sh"):
            actual = sha256_file(download_dir / name)
            if checksums.get(name) != actual:
                raise ValueError(
                    f"Downloaded {name} SHA-256 mismatch: {actual} != {checksums.get(name)}"
                )

        install_dir = tmp_path / "installed"
        env = os.environ.copy()
        env["SPORE_INSTALL_DIR"] = str(install_dir)
        run_cmd(["sh", str(download_dir / "install.sh")], env=env)
        smoke_bin_dir(
            install_dir,
            args.repo_root,
            version,
            check_scaffold=True,
        )

    if args.check_pypi:
        spec = f"{PYPI_PACKAGE}=={pep440}"
        last_error: Exception | None = None
        for attempt in range(1, 7):
            try:
                out = run_cmd(
                    [
                        "uv",
                        "tool",
                        "run",
                        "--refresh",
                        "--no-build",
                        "--from",
                        spec,
                        "spore",
                        "--version",
                    ]
                ).stdout.decode("utf-8").strip()
                if version not in out:
                    raise RuntimeError(f"Unexpected PyPI spore --version: {out!r}")
                examples = args.repo_root / "examples"
                if (
                    run_cmd(
                        [
                            "uv",
                            "tool",
                            "run",
                            "--no-build",
                            "--from",
                            spec,
                            "spore",
                            "run",
                            str(examples / "algebra.sp"),
                        ]
                    ).stdout.strip()
                    != b"41"
                ):
                    raise RuntimeError("Published PyPI spore run failed")
                last_error = None
                break
            except Exception as err:
                last_error = err
                if attempt < 6:
                    time.sleep(15)
        if last_error is not None:
            raise last_error

    print(f"verify-distribution ok ({args.target})")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    p_ver = sub.add_parser("version")
    p_ver.add_argument("--repo-root", type=Path, default=Path("."))
    p_ver.set_defaults(func=cmd_version)

    p_tag = sub.add_parser("verify-tag")
    p_tag.add_argument("--tag", required=True)
    p_tag.add_argument("--repo-root", type=Path, default=Path("."))
    p_tag.add_argument("--expected-sha")
    p_tag.add_argument("--main-ref", default="origin/main")
    p_tag.add_argument("--no-main-ancestry", dest="check_main_ancestry", action="store_false")
    p_tag.set_defaults(func=cmd_verify_tag)

    p_pack = sub.add_parser("pack-native")
    p_pack.add_argument("--target", required=True, choices=NATIVE_TARGETS)
    p_pack.add_argument("--bin-dir", type=Path, required=True)
    p_pack.add_argument("--out-dir", type=Path, required=True)
    p_pack.add_argument("--commit", required=True)
    p_pack.add_argument("--rustc-version", required=True)
    p_pack.add_argument("--repo-root", type=Path, default=Path("."))
    p_pack.set_defaults(func=cmd_pack_native)

    p_smoke_n = sub.add_parser("smoke-native")
    p_smoke_n.add_argument("--archive", type=Path)
    p_smoke_n.add_argument("--bin-dir", type=Path)
    p_smoke_n.add_argument("--expected-version")
    p_smoke_n.add_argument("--repo-root", type=Path, default=Path("."))
    p_smoke_n.add_argument("--check-scaffold", action="store_true")
    p_smoke_n.set_defaults(func=cmd_smoke_native)

    p_smoke_p = sub.add_parser("smoke-python")
    p_smoke_p.add_argument("--dist", type=Path, required=True)
    p_smoke_p.add_argument("--repo-root", type=Path, default=Path("."))
    p_smoke_p.add_argument("--is-sdist", action="store_true")
    p_smoke_p.add_argument("--check-scaffold", action="store_true")
    p_smoke_p.set_defaults(func=cmd_smoke_python)

    p_asm = sub.add_parser("assemble")
    p_asm.add_argument("--input-dir", type=Path, required=True)
    p_asm.add_argument("--out-dir", type=Path, required=True)
    p_asm.add_argument("--pypi-dir", type=Path)
    p_asm.add_argument("--commit", required=True)
    p_asm.add_argument("--repo", default=DEFAULT_REPO)
    p_asm.add_argument("--repo-root", type=Path, default=Path("."))
    p_asm.add_argument("--test-install", action="store_true")
    p_asm.set_defaults(func=cmd_assemble)

    p_state = sub.add_parser("verify-state")
    p_state.add_argument("--dist", type=Path, required=True)
    p_state.add_argument("--tag", required=True)
    p_state.add_argument("--commit")
    p_state.add_argument("--tag-object")
    p_state.add_argument("--repo", default=DEFAULT_REPO)
    p_state.add_argument("--artifact-only", action="store_true")
    p_state.set_defaults(func=cmd_verify_state)

    for name, func in (("stage-draft", cmd_stage_draft), ("publish-github", cmd_publish_github)):
        p_gh = sub.add_parser(name)
        p_gh.add_argument("--dist", type=Path, required=True)
        p_gh.add_argument("--tag", required=True)
        p_gh.add_argument("--commit", required=True)
        p_gh.add_argument("--tag-object", required=True)
        p_gh.add_argument("--repo", default=DEFAULT_REPO)
        p_gh.set_defaults(func=func)

    p_dist = sub.add_parser("verify-distribution")
    p_dist.add_argument("--tag", required=True)
    p_dist.add_argument("--target", required=True, choices=NATIVE_TARGETS)
    p_dist.add_argument("--repo", default=DEFAULT_REPO)
    p_dist.add_argument("--repo-root", type=Path, default=Path("."))
    p_dist.add_argument("--check-pypi", action="store_true")
    p_dist.set_defaults(func=cmd_verify_distribution)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        args.func(args)
        return 0
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as err:
        print(f"error: {err}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
