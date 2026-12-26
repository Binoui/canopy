import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class CachedCargoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.env = dict(HOME=tmp.name, PATH=f"{tmp.name}:{os.environ['PATH']}")
        subprocess.run(["git", "init", "-q", self.root], check=True)
        scripts = self.root / "scripts"
        scripts.mkdir()
        for name in ("cargo-cached", "cargo-env.sh", "cache-registry-rustc"):
            shutil.copy(Path(__file__).with_name(name), scripts)
        for name, body in {
            "cargo": 'echo "$PWD $CARGO_TARGET_DIR $CARGO_BUILD_BUILD_DIR $SCCACHE_BASEDIRS $*"',
            "rustc": "echo direct",
            "sccache": 'echo "cached $*"',
        }.items():
            tool = self.root / name
            tool.write_text("#!/bin/sh\n" + body + "\n")
            tool.chmod(0o755)

    def invoke(self, *args, **env):
        return subprocess.run(args, cwd=self.root / "scripts", env=dict(self.env, **env),
                              capture_output=True, text=True)

    def test_local_output_and_guards(self):
        result = self.invoke("./cargo-cached", "build", "--locked")
        self.assertEqual(result.stdout.strip(), f"{self.root} target target {self.root} build --locked")
        self.assertNotEqual(self.invoke("./cargo-cached", "build", "--target-dir=/tmp").returncode, 0)
        self.assertNotEqual(self.invoke("./cargo-cached", "build", CARGO_TARGET_DIR="/tmp").returncode, 0)
        (self.root / "target").symlink_to("/tmp")
        self.assertNotEqual(self.invoke("./cargo-cached", "build").returncode, 0)

    def test_only_registry_sources_are_shared(self):
        for path, expected in ((".cargo/registry/src/index/pkg", "cached rustc --version"),
                               ("desktop", "direct"), (".cargo/git/checkouts/pkg", "direct")):
            result = self.invoke("./cache-registry-rustc", "rustc", "--version",
                                 CARGO_MANIFEST_DIR=str(self.root / path))
            self.assertEqual(result.stdout.strip(), expected)
