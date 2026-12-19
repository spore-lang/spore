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
    # A deletion-only commit gives prek no filenames but can break the index.
    files = {INDEX, *map(Path, sys.argv[1:])}
    status = subprocess.run([*LYCHEE, *sorted(files)], check=False).returncode
    if status:
        sys.exit(status)
    public = [
        p
        for p in files
        if p != INDEX
        and p.name != "AGENTS.md"
        and not p.is_relative_to("skills")
        and not p.is_relative_to(".agents/skills")
    ]
    if public:
        for target in destinations(public):
            if target.is_relative_to(NOTES):
                sys.exit(f"Public documentation links to working notes: {target}")
    tracked = subprocess.check_output(
        ["git", "ls-files", "-z", ".agents/notes/*.md"], text=True
    )
    notes = {Path(p).resolve() for p in tracked.split("\0") if p and Path(p) != INDEX}
    if notes:
        for missing in notes - destinations([INDEX]):
            sys.exit(f"Working note missing from {INDEX}: {missing}")


if __name__ == "__main__":
    main()
