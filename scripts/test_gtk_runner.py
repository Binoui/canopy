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
echo "$*" >> "$HOME/builds"
for name in session_smoke history_smoke; do
  printf '{"reason":"compiler-artifact","target":{"name":"%s","kind":["test"]},"executable":"%s/%s"}\\n' "$name" "$HOME" "$name"
done
""")
            cargo.chmod(0o755)
            for name in ("session_smoke", "history_smoke"):
                binary = root / name
                binary.write_text("""#!/bin/bash
set -eu
[[ -z ${WAYLAND_DISPLAY:-} && $GDK_BACKEND == x11 ]]
[[ ${DISPLAY#:} -ge 200 ]]
xdotool getdisplaygeometry >/dev/null
cat "/tmp/.X${DISPLAY#:}-lock" >> "$HOME/pids"
echo "$XDG_RUNTIME_DIR" >> "$HOME/dirs"
touch "$HOME/${0##*/}.ready"
for i in {1..100}; do
    if [[ -f "$HOME/history_smoke.ready" && -f "$HOME/session_smoke.ready" ]]; then
        [[ $0 == */history_smoke ]] && exit 0
        exit 1
    fi
    sleep .02
done
exit 2
""")
                binary.chmod(0o755)
            env = dict(os.environ, HOME=tmp, PATH=f"{tmp}:{os.environ['PATH']}",
                       WAYLAND_DISPLAY="unused", CANOPY_SMOKE_JOBS="2")
            for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"):
                env.pop(key, None)
            result = subprocess.run([CHECK, CHECK.parents[4], "history_smoke", "session_smoke"],
                                    text=True, capture_output=True, env=env, timeout=30)
            self.assertEqual(result.returncode, 1, result)
            self.assertIn("FAIL  session_smoke", result.stdout)
            self.assertIn("ok    history_smoke", result.stdout)
            self.assertEqual(len((root / "builds").read_text().splitlines()), 1)
            pids = (root / "pids").read_text().split()
            self.assertEqual(len(set(pids)), 2)
            for pid in pids:
                self.assertFalse(Path("/proc", pid).exists())
            dirs = (root / "dirs").read_text().splitlines()
            self.assertEqual(len(set(dirs)), 2)
            self.assertFalse(any(Path(d).exists() for d in dirs))
