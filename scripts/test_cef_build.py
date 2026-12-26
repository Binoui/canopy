import os
import platform
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class CefBuildTests(unittest.TestCase):
    @unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64",
                         "The CEF helper targets Linux x86-64")
    def test_build_uses_the_requested_compile_budget(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cef = root / "desktop/cef"
            cef.mkdir(parents=True)
            script = cef / "build"
            shutil.copy(Path(__file__).resolve().parents[1] / "desktop/cef/build", script)
            settings = dict(line.split("=", 1) for line in script.read_text().splitlines()
                            if line.startswith(("version=", "sha=")))
            sdk = root / "desktop/target/cef" / f"cef_binary_{settings['version']}_linux64_minimal"
            sdk.mkdir(parents=True)
            (sdk / (".verified-" + settings["sha"])).touch()
            # Keep the fixture offline even if the SDK layout changes.
            (root / "curl").symlink_to(shutil.which("false"))
            cmake = root / "cmake"
            cmake.write_text("""#!/bin/bash
if [[ $1 == --build ]]; then
    echo "$3 $4" > "$HOME/jobs"
    exit 1
fi
""")
            cmake.chmod(0o755)
            for cargo, cmake_jobs, expected in [("", "", 6), ("2", "", 2), ("12", "", 6),
                                                ("-1", "", 6), ("2", "3", 3)]:
                with self.subTest(cargo=cargo, cmake=cmake_jobs):
                    env = dict(PATH=f"{root}:{os.defpath}", HOME=tmp,
                               CARGO_BUILD_JOBS=cargo, CMAKE_BUILD_PARALLEL_LEVEL=cmake_jobs)
                    result = subprocess.run([script], env=env, capture_output=True)
                    self.assertEqual(result.returncode, 1)
                    self.assertEqual((root / "jobs").read_text().strip(), f"-j {expected}")
                    (root / "jobs").unlink()
