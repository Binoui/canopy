import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


CHECK = Path(__file__).resolve().parents[1] / ".agents/skills/verify-canopy/scripts/check.sh"


@unittest.skipUnless(shutil.which("Xvfb") and shutil.which("xdotool"), "requires Xvfb and xdotool")
class GtkRunnerTest(unittest.TestCase):
    def test_isolated_display_and_failure_status(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cargo = root / "cargo"
            cargo.write_text("""#!/bin/bash
set -eu
[[ -z ${WAYLAND_DISPLAY:-} && $GDK_BACKEND == x11 ]]
[[ ${DISPLAY#:} -ge 200 ]]
xdotool getdisplaygeometry >/dev/null
cat "/tmp/.X${DISPLAY#:}-lock" >> "$HOME/pids"
[[ ${!#} == good_smoke ]]
""")
            cargo.chmod(0o755)
            env = dict(os.environ, HOME=tmp, PATH=f"{tmp}:{os.environ['PATH']}", WAYLAND_DISPLAY="unused")
            for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"):
                env.pop(key, None)
            result = subprocess.run([CHECK, CHECK.parents[4], "bad_smoke", "good_smoke"],
                                    text=True, capture_output=True, env=env, timeout=30)
            self.assertEqual(result.returncode, 1, result)
            self.assertIn("FAIL  bad_smoke", result.stdout)
            self.assertIn("ok    good_smoke", result.stdout)
            pids = (root / "pids").read_text().split()
            self.assertEqual(len(set(pids)), 2)
            for pid in pids:
                self.assertFalse(Path("/proc", pid).exists())
