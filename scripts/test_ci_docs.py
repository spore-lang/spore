"""Exercise the workflow classifier on real Git trees."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("ci_docs.py").resolve()


class DocumentationScope(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.git("init", "-q")
        for name in ("README.md", "README.zh-CN.md", "lib.rs"):
            (self.root / name).write_text(name)
        self.base = self.commit()
        (self.root / "docs").mkdir()

    def command(self, *args):
        # A commit hook may supply its own index and worktree.
        env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        return subprocess.check_output(args, cwd=self.root, env=env, text=True).strip()

    def git(self, *args):
        return self.command("git", *args)

    def commit(self):
        self.git("add", "-A")
        self.git(
            "-c", "user.name=CI", "-c", "user.email=ci@example.org",
            "commit", "-qm", "fixture", "--allow-empty", "--no-gpg-sign",
        )
        return self.git("rev-parse", "HEAD")

    def classify(self, base, head):
        result = self.command(sys.executable, "-I", str(SCRIPT), base, head)
        return dict(line.split("=") for line in result.splitlines())

    def test_guides_and_packaged_readme(self):
        (self.root / "docs/README.md").write_text("Guide")
        (self.root / "docs/快速上手.md").write_text("Guide")
        (self.root / "README.zh-CN.md").write_text("Guide")
        guide = self.commit()
        self.assertEqual(self.classify(self.base, guide), {"only": "true", "readme": "false"})
        (self.root / "README.md").write_text("Guide")
        packaged = self.commit()
        self.assertEqual(self.classify(guide, packaged), {"only": "true", "readme": "true"})
        self.assertEqual(self.classify(self.base, packaged)["only"], "false")
        self.assertEqual(self.classify(guide, guide)["only"], "false")
        self.assertEqual(self.classify("", packaged)["only"], "false")

    def test_source_change_beyond_first_300_paths(self):
        for i in range(301):
            (self.root / f"docs/{i}.md").write_text("Guide")
        (self.root / "lib.rs").write_text("fn main() {}")
        self.assertEqual(self.classify(self.base, self.commit())["only"], "false")

    def test_readme_with_a_workflow_change(self):
        (self.root / "README.md").write_text("Release")
        workflow = self.root / ".github/workflows/ci.yml"
        workflow.parent.mkdir(parents=True)
        workflow.write_text("name: CI")
        self.assertEqual(self.classify(self.base, self.commit()), {"only": "false", "readme": "false"})

    def test_rename_into_docs(self):
        (self.root / "lib.rs").rename(self.root / "docs/old.md")
        self.assertEqual(self.classify(self.base, self.commit())["only"], "false")

    def test_symlink(self):
        (self.root / "docs/README.md").symlink_to("../lib.rs")
        self.assertEqual(self.classify(self.base, self.commit())["only"], "false")

    def test_empty_and_unrelated_markdown(self):
        empty = self.commit()
        self.assertEqual(self.classify(self.base, empty)["only"], "false")
        (self.root / "AGENTS.md").write_text("Instructions")
        self.assertEqual(self.classify(empty, self.commit())["only"], "false")


if __name__ == "__main__":
    unittest.main()
