"""Check local links and keep temporary research out of the published docs."""

import subprocess
import sys
from pathlib import Path
from urllib.parse import urlsplit
from urllib.request import url2pathname

LYCHEE = ["lychee", "--offline", "--scheme", "file", "--no-progress"]
INDEX = Path(".agents/notes/README.md")
NOTES = INDEX.parent.resolve()


def destinations(files):
    links = subprocess.check_output([*LYCHEE, "--dump", *files], text=True)
    return {
        Path(url2pathname(urlsplit(link).path)).resolve() for link in links.splitlines()
    }


def main():
    files = list(map(Path, sys.argv[1:]))
    status = subprocess.run([*LYCHEE, *files], check=False).returncode
    if status:
        sys.exit(status)
    public = [
        p
        for p in files
        if p != INDEX and p.name != "AGENTS.md" and "skills" not in p.parts
    ]
    if public:
        for target in destinations(public):
            if target.is_relative_to(NOTES):
                sys.exit(f"Public documentation links to working notes: {target}")
    if any(p.is_relative_to(INDEX.parent) for p in files):
        tracked = subprocess.check_output(
            ["git", "ls-files", "-z", ".agents/notes/*.md"], text=True
        )
        notes = {
            Path(p).resolve() for p in tracked.split("\0") if p and Path(p) != INDEX
        }
        for missing in notes - destinations([INDEX]):
            sys.exit(f"Working note missing from {INDEX}: {missing}")


if __name__ == "__main__":
    main()
