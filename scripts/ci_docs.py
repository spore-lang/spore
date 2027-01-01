"""Classify the checked-out PR or queue tree against its event base."""

import re
import subprocess
import sys


def docs_only(base, head):
    # A PR merge can have a synthetic stack parent. Never guess a missing base.
    revisions = subprocess.check_output(["git", "rev-parse", "HEAD", "HEAD^1"])
    if revisions.decode().splitlines() != [head, base]:
        return False, False

    # NUL records keep even unusual Git paths intact. With no rename detection,
    # moving a source file into docs also reports its deletion.
    diff = subprocess.check_output([
        "git", "diff", "--raw", "-z", "--no-renames", "--ignore-submodules=none", "HEAD^1", "HEAD", "--",
    ])
    records = iter(diff.split(b"\0"))
    readme = False
    for header in records:
        if not header:
            break
        old, new, _, _, status = header.split()
        path = next(records)
        if (old, new, status) not in {
            (b":000000", b"100644", b"A"),
            (b":100644", b"100644", b"M"),
        }:
            return False, False
        if not re.fullmatch(rb"README(?:\.zh-CN)?\.md|docs/[^./\r\n][^/\r\n]*\.md", path):
            return False, False
        readme |= path == b"README.md"
    return bool(diff), readme


if __name__ == "__main__":
    try:
        only, readme = docs_only(*sys.argv[1:])
    except (OSError, subprocess.CalledProcessError, ValueError, StopIteration):
        print("::warning::Could not compare revisions. Running full checks.", file=sys.stderr)
        only, readme = False, False
    print(f"only={str(only).lower()}")
    print(f"readme={str(readme).lower()}")
