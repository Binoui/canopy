import bz2
import hashlib
import io
import os
from pathlib import Path
import platform
import re
import subprocess
import tarfile
import tempfile
import unittest


BUILD = Path(__file__).resolve().parents[1] / "desktop/cef/build"


@unittest.skipUnless((platform.system(), platform.machine()) == ("Linux", "x86_64"), "CEF host")
class CefCacheTest(unittest.TestCase):
    def test_only_verified_archives_cross_checkouts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cache = root / "cache"
            env = dict(os.environ, XDG_CACHE_HOME=str(cache), PATH=f"{root}:{os.defpath}")
            for command, code in (("curl", 99), ("cmake", 42)):
                stub = root / command
                stub.write_text(f"#!/bin/sh\nexit {code}\n")
                stub.chmod(0o755)
            script = BUILD.read_text()
            version = re.search(r"^version=(.+)$", script, re.M)[1]
            name = f"cef_binary_{version}_linux64_minimal"
            data = io.BytesIO()
            with tarfile.open(fileobj=data, mode="w") as archive:
                archive.addfile(tarfile.TarInfo(f"{name}/header"))
            compressed = bz2.compress(data.getvalue())
            for key, content in (("sha", compressed), ("tar_sha", data.getvalue())):
                script = re.sub(f"^{key}=.*$", f"{key}={hashlib.sha256(content).hexdigest()}",
                                script, flags=re.M)

            def build(checkout, local, expected):
                path = root / checkout / "desktop"
                (path / "cef").mkdir(parents=True)
                entry = path / "cef/build"
                entry.write_text(script)
                out = path / "target/cef"
                if local:
                    out.mkdir(parents=True)
                    (out / f"{name}.tar.bz2").write_bytes(compressed)
                result = subprocess.run(["bash", entry], env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, expected, result)
                self.assertEqual((out / name / "header").exists(), expected == 42)

            build("seed", True, 42)
            build("hit", False, 42)
            archive, = cache.rglob("*.tar")
            archive.write_bytes(b"corrupt")
            build("miss", False, 99)
            build("repair", True, 42)
            self.assertEqual(archive.read_bytes(), data.getvalue())
            env["XDG_CACHE_HOME"] = str(root / "curl")  # A file, so mkdir must fail.
            build("uncached", True, 42)
