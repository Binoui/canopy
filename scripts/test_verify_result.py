import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class ResultTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        home = Path(tmp.name)
        self.root = home / "first"
        self.other = home / "second"
        self.calls = home / "calls"
        self.env = dict(HOME=tmp.name, PATH=f"{home}:{os.environ['PATH']}")
        subprocess.run(["git", "init", "-q", self.root], check=True)
        (self.root / "scripts").mkdir()
        shutil.copy(Path(__file__).with_name("verify-result"), self.root / "scripts")
        for args in (["add", "."], ["-c", "user.name=T", "-c", "user.email=t@example.org",
                                     "commit", "-qm", "base"], ["worktree", "add", "-q", self.other]):
            subprocess.run(["git", *args], cwd=self.root, check=True)
        for tool in ("cargo", "rustc"):
            path = home / tool
            path.write_text("""#!/bin/sh
if [ "$1" = test ]; then
    echo "$*" >> "$HOME/calls"
    if [ -e "$HOME/fail" ]; then exit 7; fi
    if [ -e "$HOME/edit" ]; then touch untracked; fi
fi
""")
            path.chmod(0o755)

    def verify(self, *args, cwd=None, **extra):
        return subprocess.run(["scripts/verify-result", "core", *args], cwd=cwd or self.root,
                              env=dict(self.env, **extra), capture_output=True, text=True, timeout=10)

    def test_share_only_matching_clean_success(self):
        self.verify().check_returncode()
        self.assertIn("Reused", self.verify(cwd=self.other, CODEX_TOOL_CALL_ID="other").stdout)
        self.verify(RUSTFLAGS="-Copt-level=1").check_returncode()
        self.verify(CI="1").check_returncode()
        (self.root / "dirty").touch()
        self.verify().check_returncode()
        self.assertEqual(len(self.calls.read_text().splitlines()), 4)

    def test_failed_refresh_drops_old_result_and_mid_run_changes_are_rejected(self):
        self.verify().check_returncode()
        fail = self.calls.with_name("fail")
        fail.touch()
        self.assertEqual(self.verify("--fresh").returncode, 7)
        self.assertEqual(self.verify().returncode, 7)
        fail.unlink()
        self.calls.with_name("edit").touch()
        self.assertIn("discarded", self.verify().stderr)
