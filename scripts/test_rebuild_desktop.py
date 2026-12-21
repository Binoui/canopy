import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class RebuildDesktopTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.root = self.home / "main checkout"
        self.script = self.root / "scripts/rebuild-desktop"
        self.script.parent.mkdir(parents=True)
        shutil.copy(Path(__file__).with_name(self.script.name), self.script)
        (self.root / ".git").mkdir()
        self.launcher = self.home / ".local/bin/canopy"
        self.binary = self.launcher.with_name("canopy-gpui")
        self.previous = self.binary.with_suffix(".prev")
        shutil.copy(Path(__file__).with_name("cargo-env.sh"), self.script.parent)
        cef = self.root / "desktop/cef/build"
        cef.parent.mkdir(parents=True)
        cef.write_text("""#!/bin/bash
set -eu
[[ $CARGO_TARGET_DIR == "$HOME/main checkout/target" ]]
mkdir -p "$CARGO_TARGET_DIR/release"
""")
        cef.chmod(0o755)
        cargo = self.home / "cargo"
        cargo.write_text("""#!/bin/bash
set -eu
[[ $* == 'build --release --locked -p canopy-desktop --bin canopy' ]]
if [[ $BUILD == concurrent ]]; then
    if BUILD=other scripts/rebuild-desktop; then exit 1; fi
fi
printf '%s' "$BUILD" > "$CARGO_TARGET_DIR/release/canopy"
[[ $BUILD != failed ]]
""")
        cargo.chmod(0o755)

    def rebuild(self, build="first", *, succeeds=True):
        result = subprocess.run(
            [self.script], cwd=self.home, capture_output=True, text=True, timeout=10,
            env={"HOME": str(self.home), "PATH": f"{self.home}:{os.defpath}", "BUILD": build},
        )
        self.assertEqual(result.returncode == 0, succeeds, result.stdout + result.stderr)

    def test_install_then_upgrade_preserves_running_binary(self):
        self.rebuild()
        self.assertTrue(self.launcher.is_symlink())
        self.assertEqual(self.launcher.resolve(), self.binary)
        self.assertTrue(os.access(self.launcher, os.X_OK))
        self.assertFalse(self.previous.exists())
        with self.launcher.open() as running:
            self.rebuild("second")
            self.assertEqual(running.read(), "first")
        self.assertEqual(self.launcher.read_text(), "second")
        self.assertEqual(self.previous.read_text(), "first")
        self.assertTrue(os.access(self.previous, os.X_OK))

    def test_worktree_rejected_before_setup(self):
        git = self.root / ".git"
        git.rmdir()
        git.write_text("gitdir: elsewhere")
        self.rebuild(succeeds=False)
        self.assertFalse((self.root / "target").exists())
        self.assertFalse(self.launcher.parent.exists())

    def test_failed_build_leaves_install_untouched(self):
        self.rebuild()
        self.rebuild("failed", succeeds=False)
        self.assertEqual(self.launcher.read_text(), "first")
        self.assertFalse(self.previous.exists())

    def test_refuses_symlinks_in_place_of_executables(self):
        self.launcher.parent.mkdir(parents=True)
        other = self.home / "other"
        other.write_text("unrelated")
        other.chmod(0o755)
        for path in (self.binary, self.previous):
            with self.subTest(path=path):
                path.symlink_to(other)
                self.rebuild(succeeds=False)
                self.assertEqual(path.readlink(), other)
                self.assertEqual(other.read_text(), "unrelated")
                self.assertFalse(self.launcher.is_symlink())
                path.unlink()

    def test_refuses_unrelated_launcher(self):
        self.rebuild()
        self.launcher.unlink()
        self.launcher.symlink_to("other")
        self.rebuild("second", succeeds=False)
        self.assertEqual(self.launcher.readlink(), Path("other"))
        self.assertEqual(self.binary.read_text(), "first")
        self.launcher.unlink()
        self.launcher.write_text("custom")
        self.rebuild("second", succeeds=False)
        self.assertEqual(self.launcher.read_text(), "custom")
        self.assertEqual(self.binary.read_text(), "first")
        self.assertFalse(self.previous.exists())

    def test_second_rebuild_cannot_publish_during_the_first(self):
        self.rebuild("concurrent")
        self.assertEqual(self.launcher.read_text(), "concurrent")
        self.assertFalse(self.previous.exists())


if __name__ == "__main__":
    unittest.main()
