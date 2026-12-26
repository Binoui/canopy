import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest
from unittest.mock import patch


api = runpy.run_path(str(Path(__file__).with_name("check-changed")))
plan, core = api["plan"], api["CORE"]


class ChangedTests(unittest.TestCase):
    def test_packages_and_filters(self):
        self.assertEqual(plan(["src/browser/bookmarks.rs", "src/browser/bookmarks/edit.rs",
                               "src/browser/ledger/mod.rs"]), [core + ("--", "bookmark", "ledger")])
        self.assertEqual(plan(["desktop/src/main.rs", "android/app/src/Main.kt"]),
                         [api["ANDROID"], api["TEST"] + ("-p", "canopy-desktop")])
        self.assertEqual(plan(["docs/guide.md"]), [])
        self.assertIn(core, plan(["src/lib.rs", "src/browser/bookmarks.rs"]))
        self.assertIn(api["TEST"] + ("--workspace",), plan(["unknown"]))

    def test_no_matching_tests_falls_back(self):
        with patch("subprocess.run", return_value=subprocess.CompletedProcess([], 0, b"running 0 tests")) as call:
            api["run"](core + ("--", "some_filter"))
            self.assertEqual(call.call_args.args[0], core)

    def test_git_includes_commits_rename_deletion_and_untracked(self):
        with tempfile.TemporaryDirectory() as root:
            self.addCleanup(os.chdir, os.getcwd())
            os.chdir(root)

            def git(*args):
                subprocess.run(["git", *args], check=True, capture_output=True)

            git("init")
            Path("old").touch()
            Path("gone").touch()
            git("add", ".")
            git("-c", "user.name=T", "-c", "user.email=t@example.org", "commit", "-m", "base")
            git("branch", "base")
            Path("committed").touch()
            git("add", ".")
            git("-c", "user.name=T", "-c", "user.email=t@example.org", "commit", "-m", "edit")
            git("mv", "old", "new")
            Path("gone").unlink()
            Path("new\nfile").touch()
            self.assertEqual(api["changed"]("base"), ["committed", "gone", "new", "new\nfile", "old"])
