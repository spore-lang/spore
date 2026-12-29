#!/usr/bin/env python3
"""Validate Spore user and maintainer skills, code blocks, and helper scripts."""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
USER_SKILLS_DIR = ROOT / "skills"
MAINTAINER_SKILLS_DIR = ROOT / ".agents" / "skills"
SPORE_CHECK_SCRIPT = USER_SKILLS_DIR / "spore-verify" / "scripts" / "spore_check.sh"

FRONTMATTER_RE = re.compile(r"\A---\n(.*?)\n---\n", re.DOTALL)
FENCE_RE = re.compile(r"(^|\n)```[^\n]*\n.*?\n```(?=\n|\Z)", re.DOTALL)
SPORE_BLOCK_RE = re.compile(r"(^|\n)```spore\n(.*?)\n```(?=\n|\Z)", re.DOTALL)
INLINE_CODE_RE = re.compile(r"`[^`\n]+`")
MD_LINK_RE = re.compile(r"(?<!!)\[[^\]]+\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
HEADING_RE = re.compile(r"^(#{1,6})\s+(.+?)\s*$", re.MULTILINE)
TEST_FN_RE = re.compile(r"^\s*(?:pub\s+)?fn\s+test_", re.MULTILINE)


def parse_frontmatter(text: str) -> dict[str, str]:
    match = FRONTMATTER_RE.match(text)
    if not match:
        raise ValueError("missing YAML frontmatter delimited by ---")
    lines = match.group(1).splitlines()
    data: dict[str, str] = {}
    i = 0
    while i < len(lines):
        line = lines[i]
        if not line.strip() or line.lstrip().startswith("#"):
            i += 1
            continue
        if ":" not in line or line[0].isspace():
            raise ValueError(f"malformed frontmatter line: {line!r}")
        key, raw_val = line.split(":", 1)
        key = key.strip()
        val = raw_val.strip()
        if val in {">", ">-", "|", "|-"}:
            i += 1
            block: list[str] = []
            while i < len(lines) and (lines[i].startswith(" ") or not lines[i].strip()):
                block.append(lines[i].strip())
                i += 1
            data[key] = " ".join(part for part in block if part).strip()
        else:
            data[key] = val.strip("\"'")
            i += 1
    return data


def heading_slugs(md_text: str) -> set[str]:
    stripped = FENCE_RE.sub("\n", md_text)
    counts: dict[str, int] = {}
    slugs: set[str] = set()
    for match in HEADING_RE.finditer(stripped):
        raw = match.group(2).strip()
        raw = re.sub(r"`([^`]+)`", r"\1", raw)
        raw = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", raw)
        slug = raw.lower()
        slug = re.sub(r"[^\w\s-]", "", slug)
        slug = re.sub(r"\s+", "-", slug).strip("-")
        if slug in counts:
            counts[slug] += 1
            slugs.add(f"{slug}-{counts[slug]}")
        else:
            counts[slug] = 0
            slugs.add(slug)
    return slugs


def iter_markdown_links(md_text: str) -> list[str]:
    cleaned = FENCE_RE.sub("\n", md_text)
    cleaned = INLINE_CODE_RE.sub("", cleaned)
    return [m.group(1) for m in MD_LINK_RE.finditer(cleaned)]


def check_skill_tree(base_dir: Path, *, self_contained: bool) -> list[str]:
    errors: list[str] = []
    if not base_dir.is_dir():
        return [f"missing skills directory: {base_dir.relative_to(ROOT)}"]
    skill_dirs = sorted(p for p in base_dir.iterdir() if p.is_dir())
    if not skill_dirs:
        return [f"no skill directories found under {base_dir.relative_to(ROOT)}"]

    slug_cache: dict[Path, set[str]] = {}

    def get_slugs(path: Path) -> set[str]:
        if path not in slug_cache:
            slug_cache[path] = heading_slugs(path.read_text(encoding="utf-8"))
        return slug_cache[path]

    for skill_dir in skill_dirs:
        skill_md = skill_dir / "SKILL.md"
        rel_skill = skill_dir.relative_to(ROOT)
        if not skill_md.is_file():
            errors.append(f"{rel_skill}: missing SKILL.md")
            continue
        text = skill_md.read_text(encoding="utf-8")
        try:
            fm = parse_frontmatter(text)
        except ValueError as exc:
            errors.append(f"{skill_md.relative_to(ROOT)}: {exc}")
            continue
        name = fm.get("name", "")
        desc = fm.get("description", "")
        if name != skill_dir.name:
            errors.append(
                f"{skill_md.relative_to(ROOT)}: frontmatter name {name!r} != directory {skill_dir.name!r}"
            )
        if not desc:
            errors.append(f"{skill_md.relative_to(ROOT)}: empty frontmatter description")

        boundary = skill_dir.resolve() if self_contained else ROOT.resolve()
        for md_file in sorted(skill_dir.rglob("*.md")):
            md_text = md_file.read_text(encoding="utf-8")
            rel_md = md_file.relative_to(ROOT)
            for raw_target in iter_markdown_links(md_text):
                if raw_target.startswith(("http://", "https://", "mailto:")):
                    continue
                target_path_str, _, anchor = raw_target.partition("#")
                if not target_path_str:
                    if anchor and anchor not in get_slugs(md_file):
                        errors.append(f"{rel_md}: broken local anchor #{anchor}")
                    continue
                if target_path_str.startswith("/"):
                    errors.append(f"{rel_md}: absolute link not allowed: {raw_target}")
                    continue
                resolved = (md_file.parent / target_path_str).resolve()
                if not resolved.is_relative_to(boundary):
                    scope = f"skill root {rel_skill}" if self_contained else "repository root"
                    errors.append(
                        f"{rel_md}: relative link {raw_target!r} escapes {scope}"
                    )
                    continue
                if not resolved.exists():
                    errors.append(f"{rel_md}: broken relative link {raw_target!r}")
                    continue
                if anchor and resolved.is_file() and resolved.suffix == ".md":
                    if anchor not in get_slugs(resolved):
                        errors.append(
                            f"{rel_md}: broken anchor #{anchor} in target {target_path_str!r}"
                        )
    return errors


def resolve_spore_bin(explicit: str | None) -> Path:
    if explicit:
        path = Path(explicit).resolve()
        if not path.is_file():
            raise RuntimeError(f"--spore-bin not found: {path}")
        return path
    proc = subprocess.run(
        ["cargo", "build", "--quiet", "--locked", "--bin", "spore", "--message-format=json"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"failed to build spore binary:\n{proc.stderr}")
    for line in proc.stdout.splitlines():
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        if (
            msg.get("reason") == "compiler-artifact"
            and msg.get("target", {}).get("name") == "spore"
            and msg.get("executable")
        ):
            return Path(msg["executable"])
    raise RuntimeError("cargo build did not report spore executable path")


def check_spore_code_blocks(spore_bin: Path) -> list[str]:
    errors: list[str] = []
    block_count = 0
    with tempfile.TemporaryDirectory(prefix="spore-skill-blocks-") as tmp:
        tmp_dir = Path(tmp)
        for md_file in sorted(USER_SKILLS_DIR.rglob("*.md")):
            text = md_file.read_text(encoding="utf-8")
            rel_md = md_file.relative_to(ROOT)
            for idx, match in enumerate(SPORE_BLOCK_RE.finditer(text), start=1):
                block_count += 1
                line_no = text.count("\n", 0, match.start(2)) + 1
                code = match.group(2).rstrip() + "\n"
                sample = tmp_dir / f"{md_file.stem}_{idx}.sp"
                sample.write_text(code, encoding="utf-8")

                check_res = subprocess.run(
                    [str(spore_bin), "check", str(sample)],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if check_res.returncode != 0:
                    detail = (check_res.stderr or check_res.stdout).strip()
                    errors.append(
                        f"{rel_md}:{line_no} (block #{idx}): spore check failed:\n{detail}"
                    )
                    continue

                fmt_res = subprocess.run(
                    [str(spore_bin), "format", "--check", str(sample)],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                if fmt_res.returncode != 0:
                    detail = (fmt_res.stderr or fmt_res.stdout).strip()
                    errors.append(
                        f"{rel_md}:{line_no} (block #{idx}): spore format --check failed:\n{detail}"
                    )

                if TEST_FN_RE.search(code):
                    test_res = subprocess.run(
                        [str(spore_bin), "test", str(sample)],
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    if test_res.returncode != 0:
                        detail = (test_res.stderr or test_res.stdout).strip()
                        errors.append(
                            f"{rel_md}:{line_no} (block #{idx}): spore test failed:\n{detail}"
                        )
    if block_count == 0:
        errors.append("no fenced ```spore code blocks found under skills/")
    return errors


def check_spore_verify_script(spore_bin: Path) -> list[str]:
    errors: list[str] = []
    if not SPORE_CHECK_SCRIPT.is_file():
        return [f"missing helper script: {SPORE_CHECK_SCRIPT.relative_to(ROOT)}"]

    syntax = subprocess.run(
        ["bash", "-n", str(SPORE_CHECK_SCRIPT)],
        capture_output=True,
        text=True,
        check=False,
    )
    if syntax.returncode != 0:
        return [f"bash -n failed on {SPORE_CHECK_SCRIPT.relative_to(ROOT)}:\n{syntax.stderr}"]

    with tempfile.TemporaryDirectory(prefix="spore-check-sh-") as tmp:
        tmp_dir = Path(tmp)
        sandbox = tmp_dir / "sandbox"
        sandbox.mkdir()
        clean_env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        subprocess.run(
            ["git", "init", "-q"],
            cwd=sandbox,
            env=clean_env,
            check=True,
            capture_output=True,
            text=True,
        )

        valid_test = sandbox / "valid_test.sp"
        valid_test.write_text("fn test_ok() -> Bool {\n    true\n}\n", encoding="utf-8")

        valid_main = sandbox / "valid_main.sp"
        valid_main.write_text("fn main() -> Int {\n    42\n}\n", encoding="utf-8")

        unformatted = sandbox / "unformatted.sp"
        unformatted.write_text("fn main()->Int{42}\n", encoding="utf-8")

        type_err = sandbox / "type_err.sp"
        type_err.write_text("fn bad() -> Int {\n    true\n}\n", encoding="utf-8")

        fail_test = sandbox / "fail_test.sp"
        fail_test.write_text("fn test_bad() -> Bool {\n    false\n}\n", encoding="utf-8")

        no_test = sandbox / "no_test.sp"
        no_test.write_text("fn helper(x: Int) -> Int {\n    x\n}\n", encoding="utf-8")

        base_env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(tmp_dir / "home"),
            "SPORE_BIN": str(spore_bin),
        }

        def run_case(
            label: str,
            args: list[str],
            expected_rc: int,
            *,
            env: dict[str, str] | None = None,
            expect_stdout: tuple[str, ...] = (),
            forbid_stdout: tuple[str, ...] = (),
            expect_stderr: tuple[str, ...] = (),
        ) -> None:
            res = subprocess.run(
                ["bash", str(SPORE_CHECK_SCRIPT), *args],
                cwd=sandbox,
                env=env if env is not None else base_env,
                capture_output=True,
                text=True,
                check=False,
            )
            if res.returncode != expected_rc:
                errors.append(
                    f"spore_check.sh [{label}]: expected exit {expected_rc}, got {res.returncode}\n"
                    f"stdout: {res.stdout}\nstderr: {res.stderr}"
                )
                return
            for needle in expect_stdout:
                if needle not in res.stdout:
                    errors.append(
                        f"spore_check.sh [{label}]: expected {needle!r} in stdout, got:\n{res.stdout}"
                    )
            for needle in forbid_stdout:
                if needle in res.stdout:
                    errors.append(
                        f"spore_check.sh [{label}]: unexpected {needle!r} in stdout, got:\n{res.stdout}"
                    )
            for needle in expect_stderr:
                if needle not in res.stderr:
                    errors.append(
                        f"spore_check.sh [{label}]: expected {needle!r} in stderr, got:\n{res.stderr}"
                    )

        # 1. Missing spore CLI -> UNAVAILABLE (exit 2)
        minimal_bin = tmp_dir / "empty-bin"
        minimal_bin.mkdir()
        run_case(
            "unavailable",
            [str(valid_test)],
            2,
            env={
                "PATH": f"{minimal_bin}:/usr/bin:/bin",
                "HOME": str(tmp_dir / "no-home"),
                "CARGO_HOME": str(tmp_dir / "no-cargo"),
            },
            expect_stderr=("CHECK spore UNAVAILABLE",),
        )
        # 2. Invalid CLI flag & missing file -> exit 1
        run_case("unknown-flag", ["--unknown-flag", str(valid_test)], 1)
        run_case("missing-file", [str(sandbox / "does-not-exist.sp")], 1)
        # 3. Valid check + test -> exit 0
        run_case(
            "valid-test",
            [str(valid_test)],
            0,
            expect_stdout=("CHECK spore-check exit=0", "CHECK spore-test exit=0"),
        )
        # 4. Valid check + format + interpret -> exit 0
        run_case(
            "valid-main-interpret",
            ["--format", "--interpret", str(valid_main)],
            0,
            expect_stdout=(
                "CHECK spore-format exit=0",
                "CHECK spore-check exit=0",
                "CHECK spore-interpret exit=0 run_rc=0",
            ),
        )
        # 5. Unformatted with --format -> exit 1
        run_case("unformatted", ["--format", str(unformatted)], 1)
        # 6. Type error -> exit 1
        run_case("type-error", [str(type_err)], 1)
        # 7. Failing test -> exit 1
        run_case("failing-test", [str(fail_test)], 1)
        # 8. --require-test without test_* -> exit 1
        run_case("require-test-missing", ["--require-test", str(no_test)], 1)
        # 9. --skip-test skips failing test -> exit 0
        run_case(
            "skip-test",
            ["--skip-test", str(fail_test)],
            0,
            expect_stdout=("CHECK spore-check exit=0",),
            forbid_stdout=("CHECK spore-test",),
        )
        # 10. --interpret without main skips cleanly -> exit 0
        run_case(
            "interpret-no-main",
            ["--interpret", str(no_test)],
            0,
            expect_stdout=("CHECK spore-interpret skipped",),
        )
        # 11. Cache reports go to stderr, separate from the compared outputs.
        config = Path(base_env["HOME"]) / ".config" / "spore" / "config.toml"
        config.parent.mkdir(parents=True)
        config.write_text('[cache]\nenabled = ["native"]\nreport = true\n', encoding="utf-8")
        run_case(
            "interpret-cache-report",
            ["--interpret", str(valid_main)],
            0,
            expect_stdout=("CHECK spore-interpret exit=0 run_rc=0",),
        )

    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--spore-bin", help="Path to prebuilt spore executable")
    parser.add_argument(
        "--metadata-only",
        action="store_true",
        help="Only check frontmatter and markdown link containment",
    )
    args = parser.parse_args()

    errors: list[str] = []
    errors.extend(check_skill_tree(USER_SKILLS_DIR, self_contained=True))
    errors.extend(check_skill_tree(MAINTAINER_SKILLS_DIR, self_contained=True))

    if not args.metadata_only:
        try:
            spore_bin = resolve_spore_bin(args.spore_bin)
        except RuntimeError as exc:
            errors.append(str(exc))
        else:
            errors.extend(check_spore_code_blocks(spore_bin))
            errors.extend(check_spore_verify_script(spore_bin))

    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        print(f"\nSkill validation failed with {len(errors)} error(s).", file=sys.stderr)
        return 1

    print("All user and maintainer skill checks passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
