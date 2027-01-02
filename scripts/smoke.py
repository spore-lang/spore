#!/usr/bin/env python3
"""Unified smoke verification for packaged and installed Spore toolchains.

Verifies native archives, Python wheels/sdists, live PyPI installs, install.sh
targets, and PATH installations (such as setup-spore) through one consistent
binary-directory verification suite.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile


PYPI_DIST_PREFIX = "spore_lang"
VERSIONED_CLI_BINARIES = ("spore", "sp", "sporec", "spc")
TOOL_LAUNCHER_BINARIES = ("sporex", "spx")
PYTHON_BINARIES = VERSIONED_CLI_BINARIES + TOOL_LAUNCHER_BINARIES
NATIVE_BINARIES = (*PYTHON_BINARIES, "spore-lsp")

SMOKE_SOURCE = "static main: Int = 20 + 22;\n"
SMOKE_EXPECTED_STDOUT = "42"

CLI_TIMEOUT = 15.0
BUILD_TIMEOUT = 60.0
INSTALL_TIMEOUT = 600.0

SEMVER_RE = re.compile(
    r"^(?P<major>0|[1-9][0-9]*)\.(?P<minor>0|[1-9][0-9]*)\.(?P<patch>0|[1-9][0-9]*)"
    r"(?:-(?P<pre_kind>alpha|beta|rc)\.(?P<pre_num>0|[1-9][0-9]*))?$"
)
PRE_MAP = {"alpha": "a", "beta": "b", "rc": "rc"}


def binaries_for_profile(profile: str) -> tuple[str, ...]:
    if profile == "native":
        return NATIVE_BINARIES
    if profile == "python":
        return PYTHON_BINARIES
    raise ValueError(f"Unsupported smoke profile: {profile!r}")


def semver_to_pep440(version: str) -> str:
    match = SEMVER_RE.fullmatch(version)
    if not match:
        raise ValueError(
            f"Unsupported version {version!r}; expected MAJOR.MINOR.PATCH "
            "or MAJOR.MINOR.PATCH-(alpha|beta|rc).N"
        )
    base = f"{match['major']}.{match['minor']}.{match['patch']}"
    if match["pre_kind"] is None:
        return base
    return f"{base}{PRE_MAP[match['pre_kind']]}{match['pre_num']}"


def run_cmd(
    args: list[str],
    *,
    env: dict[str, str] | None = None,
    input_bytes: bytes | None = None,
    timeout: float = CLI_TIMEOUT,
    expected_returncode: int = 0,
) -> subprocess.CompletedProcess[bytes]:
    try:
        result = subprocess.run(
            args,
            env=env,
            stdin=subprocess.DEVNULL if input_bytes is None else None,
            input=input_bytes,
            capture_output=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired as err:
        raise RuntimeError(
            f"Command timed out after {timeout:.0f}s: {' '.join(args)}"
        ) from err

    if result.returncode != expected_returncode:
        stdout = (result.stdout or b"").decode("utf-8", errors="replace").strip()
        stderr = (result.stderr or b"").decode("utf-8", errors="replace").strip()
        detail = "\n".join(part for part in (stdout, stderr) if part)
        raise RuntimeError(
            f"Command exited with {result.returncode} (expected {expected_returncode}): "
            f"{' '.join(args)}" + (f"\n{detail}" if detail else "")
        )
    return result


def verify_static_musl_binary(binary: Path) -> None:
    if shutil.which("readelf") is None:
        raise RuntimeError("Missing 'readelf' required to verify static musl linkage")
    phdrs = run_cmd(["readelf", "-lW", str(binary)]).stdout.decode(
        "utf-8", errors="replace"
    )
    dyn = run_cmd(["readelf", "-dW", str(binary)]).stdout.decode(
        "utf-8", errors="replace"
    )
    if "INTERP" in phdrs or "(NEEDED)" in dyn:
        raise RuntimeError(
            f"Expected static musl binary without PT_INTERP/DT_NEEDED: {binary}"
        )


def _lsp_frame(message: dict) -> bytes:
    body = json.dumps(message).encode("utf-8")
    return f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body


def _parse_lsp_frames(raw: bytes) -> list[dict]:
    messages: list[dict] = []
    pos = 0
    while pos < len(raw):
        header_end = raw.find(b"\r\n\r\n", pos)
        if header_end == -1:
            raise RuntimeError(f"Malformed LSP response frame: {raw[pos:]!r}")
        header_block = raw[pos:header_end].decode("ascii")
        content_length: int | None = None
        for line in header_block.split("\r\n"):
            if line.lower().startswith("content-length:"):
                content_length = int(line.split(":", 1)[1].strip())
        if content_length is None:
            raise RuntimeError(f"LSP frame missing Content-Length: {header_block!r}")
        body_start = header_end + 4
        body_end = body_start + content_length
        if body_end > len(raw):
            raise RuntimeError(
                f"Truncated LSP frame: expected {content_length} bytes, "
                f"got {len(raw) - body_start}"
            )
        messages.append(json.loads(raw[body_start:body_end].decode("utf-8")))
        pos = body_end
    return messages


def verify_lsp(
    lsp_bin: Path,
    *,
    expected_version: str | None,
    env: dict[str, str],
) -> None:
    help_res = run_cmd([str(lsp_bin), "--help"], env=env)
    help_out = help_res.stdout.decode("utf-8")
    if "Usage: spore-lsp" not in help_out or help_res.stderr:
        raise RuntimeError(
            f"Unexpected spore-lsp --help output: stdout={help_out!r} stderr={help_res.stderr!r}"
        )

    ver_res = run_cmd([str(lsp_bin), "--version"], env=env)
    ver_out = ver_res.stdout.decode("utf-8").strip()
    if ver_res.stderr:
        raise RuntimeError(f"Unexpected spore-lsp --version stderr: {ver_res.stderr!r}")
    if expected_version:
        expected_line = f"spore-lsp {expected_version}"
        if ver_out != expected_line:
            raise RuntimeError(
                f"Unexpected spore-lsp --version output {ver_out!r}; expected {expected_line!r}"
            )
    elif not ver_out.startswith("spore-lsp "):
        raise RuntimeError(f"Unexpected spore-lsp --version output: {ver_out!r}")

    bad_res = run_cmd(
        [str(lsp_bin), "--unknown-flag"], env=env, expected_returncode=2
    )
    bad_err = bad_res.stderr.decode("utf-8")
    if bad_res.stdout or "spore-lsp:" not in bad_err or "--help" not in bad_err:
        raise RuntimeError(
            f"Unexpected spore-lsp --unknown-flag output: "
            f"stdout={bad_res.stdout!r} stderr={bad_err!r}"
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
            _lsp_frame(
                {"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": None}
            ),
            _lsp_frame({"jsonrpc": "2.0", "method": "exit", "params": None}),
        ]
    )
    result = run_cmd([str(lsp_bin), "--stdio"], env=env, input_bytes=payload)
    if result.stderr:
        raise RuntimeError(
            f"Unexpected spore-lsp --stdio stderr: {result.stderr.decode('utf-8', errors='replace')!r}"
        )
    frames = _parse_lsp_frames(result.stdout)
    if len(frames) != 2:
        raise RuntimeError(f"Expected 2 LSP responses, got {len(frames)}: {frames!r}")

    init_resp, shutdown_resp = frames
    if init_resp.get("id") != 1:
        raise RuntimeError(f"Unexpected LSP initialize response id: {init_resp!r}")
    init_result = init_resp.get("result")
    if not isinstance(init_result, dict) or not isinstance(
        init_result.get("capabilities"), dict
    ):
        raise RuntimeError(f"LSP initialize missing capabilities: {init_resp!r}")
    server_info = init_result.get("serverInfo", {})
    if server_info.get("name") != "spore-lsp":
        raise RuntimeError(f"Unexpected LSP serverInfo.name: {server_info!r}")
    if expected_version and server_info.get("version") != expected_version:
        raise RuntimeError(
            f"Unexpected LSP serverInfo.version {server_info.get('version')!r}; "
            f"expected {expected_version!r}"
        )
    if shutdown_resp.get("id") != 2 or shutdown_resp.get("result") is not None:
        raise RuntimeError(f"Unexpected LSP shutdown response: {shutdown_resp!r}")


def verify_bin_dir(
    bin_dir: Path,
    *,
    expected_version: str | None,
    profile: str,
) -> None:
    expected_bins = binaries_for_profile(profile)
    for name in expected_bins:
        binary = bin_dir / name
        if not binary.is_file() or not os.access(binary, os.X_OK):
            raise ValueError(f"Missing executable binary: {binary}")

    with tempfile.TemporaryDirectory(prefix="spore-smoke-") as tmp:
        tmp_path = Path(tmp)
        home_dir = tmp_path / "home"
        spore_home = tmp_path / "spore-home"
        cache_dir = tmp_path / "cache"
        tmp_dir = tmp_path / "tmp"
        work_dir = tmp_path / "work"
        for directory in (home_dir, spore_home, cache_dir, tmp_dir, work_dir):
            directory.mkdir()

        isolated_env = {
            "PATH": "",
            "HOME": str(home_dir),
            "TMPDIR": str(tmp_dir),
            "SPORE_HOME": str(spore_home),
            "SPORE_CACHE_DIR": str(cache_dir),
        }

        for name in PYTHON_BINARIES:
            binary = str(bin_dir / name)
            help_out = run_cmd([binary, "--help"], env=isolated_env).stdout.decode("utf-8")
            if not help_out.strip():
                raise RuntimeError(f"Empty {name} --help output")

        for name in VERSIONED_CLI_BINARIES:
            cmd = [str(bin_dir / name), "--version"]
            ver_out = run_cmd(cmd, env=isolated_env).stdout.decode("utf-8").strip()
            if not ver_out:
                raise RuntimeError(f"Empty {name} --version output")
            if expected_version and expected_version not in ver_out:
                raise RuntimeError(
                    f"Unexpected {name} --version output {ver_out!r}; "
                    f"expected {expected_version!r}"
                )

        source = work_dir / "main.sp"
        source.write_text(SMOKE_SOURCE, encoding="utf-8")

        run_cmd([str(bin_dir / "sp"), "check", str(source)], env=isolated_env)

        for cmd in (
            [str(bin_dir / "spore"), "run", str(source)],
            [str(bin_dir / "sporec"), "run", str(source)],
            [str(bin_dir / "spc"), "run", str(source)],
            [str(bin_dir / "sporex"), str(source)],
            [str(bin_dir / "spx"), str(source)],
        ):
            out = (
                run_cmd(cmd, env=isolated_env, timeout=BUILD_TIMEOUT)
                .stdout.decode("utf-8")
                .strip()
            )
            if out != SMOKE_EXPECTED_STDOUT:
                raise RuntimeError(
                    f"{' '.join(cmd)} returned {out!r}, expected {SMOKE_EXPECTED_STDOUT!r}"
                )

        built = work_dir / "hello"
        run_cmd(
            [str(bin_dir / "spore"), "build", str(source), "-o", str(built)],
            env=isolated_env,
            timeout=BUILD_TIMEOUT,
        )
        built_out = (
            run_cmd([str(built)], env=isolated_env).stdout.decode("utf-8").strip()
        )
        if built_out != SMOKE_EXPECTED_STDOUT:
            raise RuntimeError(
                f"Built binary returned {built_out!r}, expected {SMOKE_EXPECTED_STDOUT!r}"
            )

        if profile == "native":
            verify_lsp(
                bin_dir / "spore-lsp",
                expected_version=expected_version,
                env=isolated_env,
            )


def verify_wheel_metadata(dist_path: Path, expected_prefix: str) -> None:
    with zipfile.ZipFile(dist_path, "r") as wheel:
        bad_member = wheel.testzip()
        if bad_member is not None:
            raise ValueError(f"Corrupt member {bad_member!r} in wheel {dist_path.name}")
        names = set(wheel.namelist())
        metadata_path = f"{expected_prefix}.dist-info/METADATA"
        if metadata_path not in names:
            raise ValueError(
                f"Wheel {dist_path.name!r} is missing expected {metadata_path}"
            )
        metadata = wheel.read(metadata_path).decode("utf-8")
        if "Name: spore-lang" not in metadata:
            raise ValueError(
                f"Wheel {dist_path.name!r} METADATA missing 'Name: spore-lang'"
            )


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


def cmd_dir(args: argparse.Namespace) -> None:
    verify_bin_dir(
        args.bin_dir.resolve(),
        expected_version=args.expected_version,
        profile=args.profile,
    )
    print(f"smoke dir ok ({args.profile})")


def cmd_path(args: argparse.Namespace) -> None:
    expected_bins = binaries_for_profile(args.profile)
    resolved_dirs: dict[str, Path] = {}
    for name in expected_bins:
        located = shutil.which(name)
        if located is None:
            raise RuntimeError(f"Binary {name!r} not found on PATH")
        resolved_dirs[name] = Path(located).resolve().parent

    unique_dirs = set(resolved_dirs.values())
    if len(unique_dirs) != 1:
        detail = ", ".join(f"{k}={v}" for k, v in sorted(resolved_dirs.items()))
        raise RuntimeError(
            f"PATH binaries do not resolve to a single directory: {detail}"
        )

    bin_dir = next(iter(unique_dirs))
    if args.expected_dir is not None and bin_dir != args.expected_dir.resolve():
        raise RuntimeError(
            f"PATH resolved Spore binaries from {bin_dir}, "
            f"expected {args.expected_dir.resolve()}"
        )

    verify_bin_dir(
        bin_dir,
        expected_version=args.expected_version,
        profile=args.profile,
    )
    print(f"smoke path ok ({args.profile}: {bin_dir})")


def verify_cabi_sdk(root: Path, bin_dir: Path, target: str | None) -> None:
    sdk_dir = root / "sdk"
    header = sdk_dir / "include" / "spore.h"
    if not header.is_file():
        raise ValueError(f"Archive missing {header}")

    with tempfile.TemporaryDirectory(prefix="spore-smoke-cabi-") as tmp:
        tmp_path = Path(tmp)
        pf_dir = tmp_path / "pf"
        (pf_dir / "src").mkdir(parents=True)
        (pf_dir / "spore.toml").write_text(
            '[package]\nname = "smoke-pf"\nversion = "0.1.0"\ntype = "platform"\n\n'
            '[platform]\ncontract-module = "bridge"\nadapter-function = "connect"\n'
            'host-module = "native"\nexposes = ["api"]\ntarget = "smoke-v1"\n\n'
            '[platform.c-abi]\nprefix = "smoke"\n',
            encoding="utf-8",
        )
        (pf_dir / "src" / "native.sp").write_text(
            "pub extern fn ping(n: Int) ~> Int;\n", encoding="utf-8"
        )
        (pf_dir / "src" / "api.sp").write_text(
            "import native;\npub open static App = () ~> Int;\n"
            "pub fn bump(n: Int) ~> Int { native.ping(n) }\n",
            encoding="utf-8",
        )
        (pf_dir / "src" / "bridge.sp").write_text(
            "import api;\ntype Exports { pub field run: () ~> Int; }\n"
            "fn connect(app: api.App) -> Exports { Exports { run: app } }\n",
            encoding="utf-8",
        )

        app_dir = tmp_path / "app"
        (app_dir / "src").mkdir(parents=True)
        (app_dir / "spore.toml").write_text(
            '[package]\nname = "smoke-app"\nversion = "0.1.0"\ntype = "application"\n\n'
            '[project]\nplatform = "smoke-pf"\ndefault-entry = "app"\n\n'
            '[entries.app]\npath = "main.sp"\nbinding = "main"\n\n'
            '[dependencies]\nsmoke-pf = { path = "../pf" }\n',
            encoding="utf-8",
        )
        (app_dir / "src" / "main.sp").write_text(
            "import api;\nfn main() ~> Int { api.bump(41) }\n", encoding="utf-8"
        )

        home_dir = tmp_path / "home"
        home_dir.mkdir()
        env = {
            **os.environ,
            "HOME": str(home_dir),
            "SPORE_HOME": str(tmp_path / "spore-home"),
            "SPORE_CACHE_DIR": str(tmp_path / "cache"),
        }
        run_cmd([str(bin_dir / "spore"), "build", str(app_dir)], env=env, timeout=BUILD_TIMEOUT)

        cabi_dir = app_dir / "target" / "cabi"
        for filename in ("spore.h", "smoke_host.h", "spore-cabi.pc", "cabi-manifest.json"):
            if not (cabi_dir / filename).is_file():
                raise ValueError(f"C ABI smoke build missing {cabi_dir / filename}")
        manifest = json.loads((cabi_dir / "cabi-manifest.json").read_text(encoding="utf-8"))
        expected_lib_dir = str((sdk_dir / "lib").resolve())
        if manifest.get("library_dir") != expected_lib_dir:
            raise RuntimeError(
                f"Expected cabi-manifest library_dir {expected_lib_dir!r}, "
                f"got {manifest.get('library_dir')!r}"
            )

        host_c = tmp_path / "host.c"
        host_c.write_text(
            '#include "smoke_host.h"\n'
            "#include <stdio.h>\n"
            "static SporePollResult op_ping(\n"
            "    void *env, void *op_ctx, const SporeValue *const *args, size_t argc, const SporeWake *wake) {\n"
            "  (void)env; (void)op_ctx; (void)wake;\n"
            "  int64_t x = 0;\n"
            "  if (argc != 1 || spore_value_as_i64(args[0], &x) != SPORE_OK) {\n"
            '    return (SporePollResult){SPORE_POLL_ERROR, NULL, "bad arg", 0};\n'
            "  }\n"
            "  return (SporePollResult){SPORE_POLL_READY, spore_value_i64(x + 1), NULL, 0};\n"
            "}\n"
            "int main(int argc, char **argv) {\n"
            "  if (argc < 2) return 1;\n"
            "  SporeError *err = NULL;\n"
            "  SporeChecked *checked = NULL;\n"
            "  if (spore_checked_load(argv[1], &checked, &err) != SPORE_OK) return 2;\n"
            "  SporeBindings *bindings = spore_bindings_new();\n"
            "  SmokeHostOps ops = {op_ping, NULL, NULL};\n"
            "  if (smoke_register_bindings(bindings, &ops, &err) != SPORE_OK) return 3;\n"
            "  SporeOrigin origin = smoke_expected_origin(NULL);\n"
            "  SporeProgram *program = NULL;\n"
            "  if (spore_checked_link(&checked, &origin, &bindings, &program, &err) != SPORE_OK) return 4;\n"
            "  SporeOps host_ops = {SPORE_CABI_VERSION, NULL, NULL};\n"
            "  SporeInstance *inst = NULL;\n"
            "  if (spore_program_instantiate(program, &host_ops, &inst, &err) != SPORE_OK) return 5;\n"
            "  SporeProgress progress = {SPORE_PROGRESS_RETURNED, NULL, NULL};\n"
            "  if (smoke_start_run(inst, &progress, &err) != SPORE_OK) return 6;\n"
            "  int64_t out = 0;\n"
            "  if (spore_value_as_i64(progress.value, &out) != SPORE_OK) return 7;\n"
            '  printf("%lld\\n", (long long)out);\n'
            "  spore_progress_free(&progress);\n"
            "  spore_instance_close(inst, &err);\n"
            "  spore_instance_free(inst);\n"
            "  spore_program_free(program);\n"
            "  return 0;\n"
            "}\n",
            encoding="utf-8",
        )
        host_bin = tmp_path / "smoke_host"
        lib_path = sdk_dir / "lib"
        if sys.platform == "darwin" and shutil.which("cc") and (lib_path / "libspore_cabi.dylib").is_file():
            run_cmd(
                [
                    "cc",
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-pedantic",
                    f"-I{cabi_dir}",
                    str(host_c),
                    f"-L{lib_path}",
                    f"-Wl,-rpath,{lib_path}",
                    "-lspore_cabi",
                    "-o",
                    str(host_bin),
                ],
                timeout=BUILD_TIMEOUT,
            )
            out = run_cmd([str(host_bin), str(app_dir)]).stdout.decode("utf-8").strip()
            if out != "42":
                raise RuntimeError(f"C ABI smoke host printed {out!r}, expected '42'")
        elif (
            isinstance(target, str)
            and target.endswith("-unknown-linux-musl")
            and shutil.which("musl-gcc")
            and (lib_path / "libspore_cabi.a").is_file()
        ):
            extra_libs: list[str] = []
            rustc = shutil.which("rustc")
            if rustc:
                probe = subprocess.run(
                    [rustc, "--print", "target-libdir", "--target", target],
                    capture_output=True,
                    text=True,
                    timeout=CLI_TIMEOUT,
                    check=False,
                )
                if probe.returncode == 0:
                    libunwind = (
                        Path(probe.stdout.strip()) / "self-contained" / "libunwind.a"
                    )
                    if libunwind.is_file():
                        extra_libs.append(str(libunwind))
            run_cmd(
                [
                    "musl-gcc",
                    "-static",
                    "-std=c11",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-pedantic",
                    f"-I{cabi_dir}",
                    str(host_c),
                    str(lib_path / "libspore_cabi.a"),
                    *extra_libs,
                    "-lpthread",
                    "-ldl",
                    "-lm",
                    "-o",
                    str(host_bin),
                ],
                timeout=BUILD_TIMEOUT,
            )
            out = run_cmd([str(host_bin), str(app_dir)]).stdout.decode("utf-8").strip()
            if out != "42":
                raise RuntimeError(f"C ABI smoke host printed {out!r}, expected '42'")


def cmd_native(args: argparse.Namespace) -> None:
    with tempfile.TemporaryDirectory(prefix="spore-smoke-native-") as tmp:
        tmp_path = Path(tmp)
        with tarfile.open(args.archive, mode="r:gz") as archive:
            archive.extractall(tmp_path, filter="data")
        roots = [p for p in tmp_path.iterdir() if p.is_dir()]
        if len(roots) != 1:
            raise ValueError(f"Expected single top-level directory in {args.archive}")
        root = roots[0]
        build_json = json.loads((root / "build.json").read_text(encoding="utf-8"))
        if build_json.get("schemaVersion") != 1:
            raise ValueError(f"Unsupported build.json schemaVersion: {build_json}")
        if build_json.get("binaries") != list(NATIVE_BINARIES):
            raise ValueError(f"Unexpected binaries list in build.json: {build_json}")
        sdk = build_json.get("sdk")
        if not isinstance(sdk, dict):
            raise ValueError(f"build.json missing sdk metadata: {build_json}")
        if sdk.get("include") != ["sdk/include/spore.h"] or not sdk.get("libraries"):
            raise ValueError(f"Unexpected sdk metadata in build.json: {sdk}")
        for rel in [*sdk["include"], *sdk["libraries"]]:
            if not (root / rel).is_file():
                raise ValueError(f"Archive missing SDK file {rel}")
        expected_version = args.expected_version or build_json.get("version")
        if args.expected_version and build_json.get("version") != args.expected_version:
            raise ValueError(
                f"build.json version {build_json.get('version')!r} != {args.expected_version!r}"
            )
        target = args.target or build_json.get("target")
        if args.target and build_json.get("target") != args.target:
            raise ValueError(
                f"build.json target {build_json.get('target')!r} != {args.target!r}"
            )
        for doc in ("LICENSE", "README.md"):
            if not (root / doc).is_file():
                raise ValueError(f"Archive missing {doc}")

        bin_dir = root / "bin"
        if (
            isinstance(target, str)
            and target.endswith("-unknown-linux-musl")
            and sys.platform == "linux"
        ):
            for name in NATIVE_BINARIES:
                verify_static_musl_binary(bin_dir / name)

        verify_bin_dir(
            bin_dir,
            expected_version=expected_version,
            profile="native",
        )
        verify_cabi_sdk(root, bin_dir, target)
    print(f"smoke native ok ({args.archive.name})")


def cmd_python(args: argparse.Namespace) -> None:
    pep440 = semver_to_pep440(args.expected_version)
    expected_prefix = f"{PYPI_DIST_PREFIX}-{pep440}"

    if not args.from_index:
        dist_path = Path(args.dist).resolve()
        if not dist_path.is_file():
            raise ValueError(f"Missing Python distribution file: {dist_path}")
        if not dist_path.name.startswith(expected_prefix):
            raise ValueError(
                f"Distribution {dist_path.name!r} does not start with {expected_prefix!r}"
            )
        if args.is_sdist:
            verify_sdist_metadata(dist_path, expected_prefix)
        else:
            verify_wheel_metadata(dist_path, expected_prefix)

    with tempfile.TemporaryDirectory(prefix="spore-smoke-py-") as tmp:
        venv_dir = Path(tmp) / "venv"
        venv_python = venv_dir / "bin" / "python"
        run_cmd(
            [
                "uv",
                "venv",
                "--no-project",
                "--python",
                sys.executable,
                str(venv_dir),
            ],
            timeout=BUILD_TIMEOUT,
        )

        install = ["uv", "pip", "install", "--python", str(venv_python), "--no-deps"]
        if args.from_index:
            install.extend(["--refresh", "--no-build", args.dist])
            for retries_left in reversed(range(6)):
                try:
                    run_cmd(install, timeout=BUILD_TIMEOUT)
                    break
                except (OSError, RuntimeError):
                    if not retries_left:
                        raise
                    time.sleep(15)
        else:
            if not args.is_sdist:
                install.extend(["--no-index", "--no-build", "--offline"])
            install.append(str(dist_path))
            run_cmd(install, timeout=INSTALL_TIMEOUT if args.is_sdist else BUILD_TIMEOUT)

        verify_bin_dir(
            venv_dir / "bin",
            expected_version=args.expected_version,
            profile="python",
        )
    print(f"smoke python ok ({args.dist})")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    p_dir = sub.add_parser("dir", help="Smoke-test a directory of Spore binaries")
    p_dir.add_argument("--bin-dir", type=Path, required=True)
    p_dir.add_argument("--expected-version")
    p_dir.add_argument(
        "--profile", choices=("native", "python"), default="native"
    )
    p_dir.set_defaults(func=cmd_dir)

    p_path = sub.add_parser("path", help="Smoke-test Spore binaries resolved from PATH")
    p_path.add_argument("--expected-version")
    p_path.add_argument("--expected-dir", type=Path)
    p_path.add_argument(
        "--profile", choices=("native", "python"), default="native"
    )
    p_path.set_defaults(func=cmd_path)

    p_native = sub.add_parser("native", help="Smoke-test a packaged native archive")
    p_native.add_argument("--archive", type=Path, required=True)
    p_native.add_argument("--expected-version")
    p_native.add_argument("--target")
    p_native.set_defaults(func=cmd_native)

    p_py = sub.add_parser(
        "python",
        help="Smoke-test a Python wheel, sdist, or published PyPI requirement",
    )
    p_py.add_argument("--dist", required=True)
    p_py.add_argument("--expected-version", required=True)
    mode = p_py.add_mutually_exclusive_group()
    mode.add_argument("--is-sdist", action="store_true")
    mode.add_argument("--from-index", action="store_true")
    p_py.set_defaults(func=cmd_python)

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
