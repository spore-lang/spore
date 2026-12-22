#!/usr/bin/env python3
"""Installer helper for actions/setup-spore."""

from __future__ import annotations

import hashlib
import os
from pathlib import Path
import platform
import re
import shutil
import sys
import tarfile
import tempfile
import urllib.request


BINARIES = ("spore", "sp", "sporec", "spc", "sporex", "spx", "spore-lsp")
SEMVER_RE = re.compile(
    r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    r"(?:-(alpha|beta|rc)\.(0|[1-9][0-9]*))?$"
)


def detect_target() -> str:
    system = platform.system()
    machine = platform.machine().lower()
    if system == "Linux" and machine in ("x86_64", "amd64"):
        return "x86_64-unknown-linux-musl"
    if system == "Linux" and machine in ("aarch64", "arm64"):
        return "aarch64-unknown-linux-musl"
    if system == "Darwin" and machine in ("arm64", "aarch64"):
        return "aarch64-apple-darwin"
    raise ValueError(f"Unsupported platform for Spore: {system} {machine}")


def sha256_file(path: Path) -> str:
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def parse_checksums(text: str) -> dict[str, str]:
    entries: dict[str, str] = {}
    for line in text.splitlines():
        if not line:
            continue
        match = re.fullmatch(r"([0-9a-f]{64})  (.+)", line)
        if not match:
            raise ValueError(f"Invalid SHA256SUMS line: {line!r}")
        entries[match.group(2)] = match.group(1)
    return entries


def download_file(base_url: str, filename: str, dest: Path, token: str) -> None:
    if base_url.startswith("file://"):
        src = Path(base_url.removeprefix("file://")) / filename
        shutil.copy2(src, dest)
        return
    if not base_url.startswith("https://"):
        raise ValueError(f"Refusing non-HTTPS release base URL: {base_url!r}")
    url = f"{base_url.rstrip('/')}/{filename}"
    headers = {"User-Agent": "spore-setup-action/1"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, headers=headers)
    with urllib.request.urlopen(req, timeout=120) as response, dest.open("wb") as out:
        shutil.copyfileobj(response, out)


def install_spore(env: dict[str, str]) -> tuple[str, Path]:
    raw_version = (env.get("INPUT_VERSION") or env.get("ACTION_REF") or "").strip()
    version = raw_version.removeprefix("v")
    if not SEMVER_RE.fullmatch(version):
        raise ValueError(
            f"Provide a valid SemVer 'version' input (e.g. 0.0.1-alpha.1), got {raw_version!r}"
        )

    target = detect_target()
    tag = f"v{version}"
    asset = f"spore-{version}-{target}.tar.gz"
    repo = (env.get("INPUT_REPOSITORY") or "spore-lang/spore").strip()
    token = (env.get("INPUT_TOKEN") or "").strip()
    base_url = (
        env.get("INPUT_BASE_URL") or f"https://github.com/{repo}/releases/download/{tag}"
    ).strip()

    tool_cache = Path(
        env.get("RUNNER_TOOL_CACHE") or env.get("RUNNER_TEMP") or tempfile.gettempdir()
    ).resolve()
    bin_dir = tool_cache / "spore" / version / target / "bin"
    if "\n" in str(bin_dir) or "\r" in str(bin_dir):
        raise ValueError(f"Invalid cache path: {bin_dir!r}")

    if not all((bin_dir / b).is_file() and os.access(bin_dir / b, os.X_OK) for b in BINARIES):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            archive_path = tmp_path / asset
            sums_path = tmp_path / "SHA256SUMS"
            download_file(base_url, asset, archive_path, token)
            download_file(base_url, "SHA256SUMS", sums_path, token)

            checksums = parse_checksums(sums_path.read_text(encoding="utf-8"))
            expected = checksums.get(asset)
            if not expected:
                raise ValueError(f"SHA256SUMS does not contain {asset}")
            actual = sha256_file(archive_path)
            if actual != expected:
                raise ValueError(
                    f"SHA-256 mismatch for {asset}: expected {expected}, got {actual}"
                )

            unpack_dir = tmp_path / "unpack"
            unpack_dir.mkdir()
            with tarfile.open(archive_path, mode="r:gz") as archive:
                archive.extractall(unpack_dir, filter="data")

            src_bin = unpack_dir / f"spore-{version}-{target}" / "bin"
            bin_dir.mkdir(parents=True, exist_ok=True)
            for name in BINARIES:
                src = src_bin / name
                if not src.is_file():
                    raise ValueError(f"Archive {asset} is missing binary {name}")
                dst = bin_dir / name
                tmp_dst = bin_dir / f".{name}.tmp.{os.getpid()}"
                shutil.copy2(src, tmp_dst)
                tmp_dst.chmod(0o755)
                tmp_dst.replace(dst)

    if github_path := env.get("GITHUB_PATH"):
        with Path(github_path).open("a", encoding="utf-8") as handle:
            handle.write(f"{bin_dir}\n")
    if github_output := env.get("GITHUB_OUTPUT"):
        with Path(github_output).open("a", encoding="utf-8") as handle:
            handle.write(f"version={version}\nbin_dir={bin_dir}\n")

    return version, bin_dir


def main() -> int:
    try:
        version, bin_dir = install_spore(dict(os.environ))
        print(f"Installed Spore {version} to {bin_dir}")
        return 0
    except (OSError, ValueError) as err:
        print(f"error: {err}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
