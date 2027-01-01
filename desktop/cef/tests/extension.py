import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


DESKTOP = Path(__file__).resolve().parents[2]
BUNDLED = "--load-extension=/browsing-data"
SNAPSHOT = "local-extension.json"


class Extension(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.profile = self.make_profile("One, --flag")
        self.source = self.root / "source, --switch"
        self.source.mkdir()
        self.manifest = self.source / "manifest.json"
        self.group = {"matches": ["https://example.org/*", "http://127.0.0.1/*"],
                      "js": ["page.js"], "css": ["style.css"]}
        self.data = {"manifest_version": 3, "name": "Page test", "version": "1.2",
                     "content_scripts": [self.group]}
        self.manifest.write_text(json.dumps(self.data))
        (self.source / "page.js").write_text("document.title = 'approved'")
        (self.source / "style.css").write_text("body { color: red }")
        (self.source / "secret").write_text("unrelated")
        self.snapshot = self.profile / SNAPSHOT
        shim = self.root / "bwrap"
        shim.write_text("""#!/usr/bin/python3 -I
import json, os, sys
args = sys.argv[1:]
files = {}
for i, arg in enumerate(args):
    if arg == "--file":
        files[args[i+2]] = open(int(args[i+1]), encoding="utf-8").read()
assert [os.fstat(fd).st_ino for fd in range(3, 9)] == json.loads(os.environ["SOCKETS"])
print(json.dumps([args, files]))
""")
        shim.chmod(0o700)

    def make_profile(self, name):
        path = self.root / name
        path.mkdir(mode=0o700)
        (path / "web").mkdir(mode=0o700)
        (path / "forest.sqlite3").touch()
        return path

    def command(self, *args, answer="", ok=True, profile=None):
        result = subprocess.run([DESKTOP / "extension", "--profile", profile or self.profile, *args],
                                text=True, input=answer, capture_output=True, timeout=5)
        self.assertEqual(result.returncode == 0, ok, result)
        self.assertNotIn("Traceback", result.stderr)
        return result.stdout + result.stderr

    def helper(self, mode="--canopy", profile=None):
        env = dict(os.environ, CANOPY_WEB_DIR=str((profile or self.profile) / "web"),
                   PATH=f"{self.root}:/usr/bin:/bin", CANOPY_UPLOAD_DIR="", CANOPY_INCOMING_DIR="",
                   CANOPY_GPU_DISPLAY="", WAYLAND_DISPLAY="", PROBE_DIR=str(self.root))
        result = subprocess.run(["/usr/bin/python3", "-I", "-c", """
import json, os, socket, sys
pairs = [socket.socketpair() for _ in range(3)]
for fd in range(3, 9):
    os.set_inheritable(fd, True)
os.environ["SOCKETS"] = json.dumps([os.fstat(fd).st_ino for fd in range(3, 9)])
os.execv(sys.argv[1], sys.argv[1:])
""", DESKTOP / "cef/helper", mode], env=env, capture_output=True, text=True, timeout=5)
        self.assertEqual(result.returncode, 0, result)
        args, files = json.loads(result.stdout)
        flags = [arg for arg in args if arg.startswith("--load-extension")]
        if files:
            self.assertEqual(args[args.index("--remount-ro") + 1], "/local-extension")
        self.assertNotIn(str(self.source), result.stdout)
        self.assertNotIn(str(self.snapshot), result.stdout)
        return flags, files

    def test_approval_and_removal(self):
        self.assertIn("Disabled", self.command("status"))
        for answer in ("", "yes\n", "\n"):
            prompt = self.command("enable", self.source, answer=answer, ok=False)
            for detail in ("Page test 1.2", *self.group["matches"], "passwords", "restart", "Cancelled"):
                self.assertIn(detail, prompt)
            self.assertFalse(self.snapshot.exists())
        self.command("enable", self.source, answer="enable\n")
        self.assertEqual(self.snapshot.stat().st_mode & 0o777, 0o600)
        self.data["name"] = "Replacement"
        self.manifest.write_text(json.dumps(self.data))
        self.command("enable", self.source, answer="no\n", ok=False)
        shutil.rmtree(self.source)
        status = self.command("status")
        self.assertIn("Page test 1.2", status)
        self.assertNotIn("Replacement", status)
        flags, files = self.helper()
        self.assertEqual(flags, [BUNDLED + ",/local-extension"])
        manifest = json.loads(files.pop("/local-extension/manifest.json"))
        self.assertEqual(manifest["content_scripts"], [self.group])
        self.assertEqual(files, {"/local-extension/page.js": "document.title = 'approved'",
                                 "/local-extension/style.css": "body { color: red }"})
        for _ in range(2):
            self.assertIn("Disabled", self.command("disable"))
            self.assertEqual(self.helper(), ([BUNDLED], {}))

    def test_replacement_uses_only_declared_files(self):
        for kind, name in (("css", "style.css"), ("js", "page.js")):
            self.data["content_scripts"] = [{"matches": ["https://example.org/*"], kind: [name]}]
            self.manifest.write_text(json.dumps(self.data))
            self.command("enable", self.source, answer="enable\n")
            _, files = self.helper()
            self.assertEqual(set(files), {"/local-extension/manifest.json", "/local-extension/" + name})

    def test_profile_and_helper_isolation(self):
        self.command("enable", self.source, answer="enable\n")
        other = self.make_profile("Two")
        self.assertEqual(self.helper(profile=other), ([BUNDLED], {}))
        for path in (other / SNAPSHOT, other / "web" / SNAPSHOT):
            shutil.copy(self.snapshot, path)
        self.assertEqual(self.helper(profile=other), ([BUNDLED], {}))
        self.command("status", profile=other, ok=False)
        for mode in ("--private", "--import-gtk", "--import-storage", "--check-textures",
                     "--sites=https://example.org", ""):
            with self.subTest(mode=mode):
                self.assertEqual(self.helper(mode), ([], {}))

    def test_invalid_snapshot_keeps_bundled_extension(self):
        self.command("enable", self.source, answer="enable\n")
        data = self.snapshot.read_text()
        for bad in ("{}", "[", "[" * 5000, data.replace("approved", "changed")):
            self.snapshot.write_text(bad)
            self.command("status", ok=False)
            self.assertEqual(self.helper(), ([BUNDLED], {}))
        self.snapshot.write_text(data)
        self.snapshot.chmod(0o644)
        self.assertEqual(self.helper(), ([BUNDLED], {}))
        self.snapshot.chmod(0o600)
        web = self.profile / "web" / SNAPSHOT
        self.snapshot.rename(web)
        self.snapshot.symlink_to(web)
        self.assertEqual(self.helper(), ([BUNDLED], {}))
        self.command("disable")
        self.assertEqual(web.read_text(), data)

    def test_rejects_ambiguous_or_unsupported_access(self):
        def group(**extra):
            return dict(self.data, content_scripts=[dict(self.group, **extra)])

        for bad in [
            dict(self.data, manifest_version=2), dict(self.data, name="page\x1b[2J"),
            dict(self.data, permissions=["tabs"]), dict(self.data, host_permissions=["<all_urls>"]),
            dict(self.data, background={"service_worker": "page.js"}), dict(self.data, key="key"),
            dict(self.data, content_scripts=[self.group, self.group]), group(all_frames=True),
            group(world="MAIN"), group(match_origin_as_fallback=True), group(js="../page.js"),
            group(js=["/etc/passwd"]), group(js=["../page.js"]), group(js=["--flag.js"]),
            group(js=["page.js", "extra.js"]), group(css=[]), group(matches=[]),
            *[group(matches=[site]) for site in (
                "<all_urls>", "*://host/*", "file://host/*", "https://*.org/*", "https://a@b/*",
                "http://127.1/*", "http://0x7f000001/*", "https://host:443/*", "https://host/path*",
                "https://host/*\n", "https://host./*", None)],
        ]:
            with self.subTest(bad=bad):
                self.manifest.write_text(json.dumps(bad))
                self.command("enable", self.source, answer="enable\n", ok=False)
                self.assertFalse(self.snapshot.exists())
        self.manifest.write_text('{"name":"hidden",' + json.dumps(self.data)[1:])
        self.command("enable", self.source, answer="enable\n", ok=False)

    def test_missing_profile_and_unsafe_files(self):
        for profile in (self.root, self.root / "missing", self.profile / "web", Path(".")):
            self.command("enable", self.source, answer="enable\n", profile=profile, ok=False)
        script = self.source / "page.js"
        script.unlink()
        self.command("enable", self.source, answer="enable\n", ok=False)
        for create in (lambda: script.symlink_to(self.source / "secret"),
                       lambda: os.link(self.source / "secret", script),
                       lambda: os.mkfifo(script), lambda: script.write_bytes(b"\xff"),
                       lambda: script.write_bytes(b"x" * (1024 * 1024 + 1))):
            create()
            self.command("enable", self.source, answer="enable\n", ok=False)
            script.unlink()
        self.assertFalse(self.snapshot.exists())

    def test_web_data_cannot_supply_a_source_or_profile(self):
        web = self.profile / "web"
        shutil.copytree(self.source, web / "source")
        self.command("enable", web / "source", answer="enable\n", ok=False)
        nested = self.make_profile(web / "nested")
        self.command("enable", self.source, profile=nested, answer="enable\n", ok=False)
        self.assertFalse(self.snapshot.exists())
        self.assertFalse((nested / SNAPSHOT).exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)
