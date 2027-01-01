import os
import platform
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


@unittest.skipUnless(platform.system() == "Linux" and platform.machine() == "x86_64",
                     "The CEF helper targets Linux x86-64")
class CefBuildTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.system = self.root / "usr"
        self.script = self.root / "desktop/cef/build"
        self.script.parent.mkdir(parents=True)
        source = Path(__file__).resolve().parents[1] / "desktop/cef/build"
        self.script.write_text(source.read_text().replace("PREFIX-/usr}", f"PREFIX-{self.system}}}"))
        settings = dict(line.split("=", 1) for line in source.read_text().splitlines()
                        if line.startswith(("version=", "sha=")))
        self.version = settings["version"]
        out = self.root / "desktop/target/cef"
        self.runtime = out / "runtime"
        sdk = out / f"cef_binary_{self.version}_linux64_minimal"
        (sdk / "Release").mkdir(parents=True)
        (sdk / "Resources").mkdir()
        locales = sdk / "Resources/locales"
        locales.mkdir()
        (locales / "en-US.pak").write_text("minimal")
        locales.chmod(0o555)
        (sdk / (".verified-" + settings["sha"])).touch()
        for name in ("LICENSE.txt", "CREDITS.html"):
            (sdk / name).touch()
        for name in ("libcef.so", "chrome-sandbox", "libvk_swiftshader.so", "libvulkan.so.1",
                     "v8_context_snapshot.bin", "vk_swiftshader_icd.json"):
            (sdk / "Release" / name).write_text("minimal")
        (self.root / "src").mkdir()
        for name in ("login_fields.js", "capture_core.js"):
            (self.root / "src" / name).touch()
        (self.root / "curl").symlink_to(shutil.which("false"))
        self.tool("strip", 'cp "$4" "$3"')
        self.tool("cmake", """
if [[ $1 == --build ]]; then
    echo "$3 $4" >> "$HOME/jobs"
    mkdir -p "$2"
    echo helper > "$2/cef-page"
fi
""")

    def tool(self, name, body):
        path = self.root / name
        path.write_text("#!/bin/bash\n" + body)
        path.chmod(0o755)

    def package(self, prefix, content):
        header = prefix / "include/cef/include/cef_version.h"
        header.parent.mkdir(parents=True)
        header.write_text(f'#define CEF_VERSION "{self.version}"\n')
        lib = prefix / "lib/cef"
        (lib / "locales").mkdir(parents=True)
        for name in ("libcef.so", "chrome-sandbox", "chrome_100_percent.pak", "chrome_200_percent.pak",
                     "icudtl.dat", "resources.pak", "libvk_swiftshader.so", "libvulkan.so.1",
                     "v8_context_snapshot.bin", "vk_swiftshader_icd.json", "locales/en-US.pak"):
            (lib / name).write_text(content)
            os.utime(lib / name, (1, 1))
        return header

    def build(self, expected, error=None, **options):
        env = dict(PATH=f"{self.root}:{os.defpath}", HOME=self.root, **options)
        result = subprocess.run(["bash", self.script], env=env, capture_output=True, text=True)
        if error:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(error, result.stderr)
        else:
            self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.runtime / "libcef.so").read_text(), expected)
        self.assertEqual((self.runtime / "cef-page").read_text(), "helper\n")

    def test_build_uses_the_requested_compile_budget(self):
        for cargo, cmake_jobs, expected in [("", "", 6), ("2", "", 2), ("12", "", 6),
                                            ("-1", "", 6), ("2", "3", 3)]:
            with self.subTest(cargo=cargo, cmake=cmake_jobs):
                (self.runtime / "libcef.so").unlink(missing_ok=True)
                self.build("minimal", CARGO_BUILD_JOBS=cargo, CMAKE_BUILD_PARALLEL_LEVEL=cmake_jobs)
                self.assertEqual((self.root / "jobs").read_text().splitlines()[-1], f"-j {expected}")

    def test_automatic_selection(self):
        self.build("minimal")
        header = self.package(self.system, "system")
        self.build("system")
        header.write_text(header.read_text().strip() + "-other\n")
        self.build("minimal")

    def test_override_and_cache(self):
        self.package(self.system, "system")
        first, second = self.root / "one prefix", self.root / "two"
        self.package(first, "one")
        self.package(second, "two")
        lib = second / "lib/cef"
        (lib / ".version-stale").touch()
        (lib / "cef-page").write_text("foreign")
        (lib / "resources.pak").unlink()
        (lib / "resources.pak").symlink_to(lib / "libcef.so")
        self.build("one", CANOPY_CEF_PREFIX=first)
        self.build("one", CANOPY_CEF_PREFIX=first)
        self.assertEqual(len((self.root / "jobs").read_text().splitlines()), 1)
        self.build("two", CANOPY_CEF_PREFIX=second)
        self.assertFalse((self.runtime / ".version-stale").exists())
        self.assertFalse((self.runtime / "resources.pak").is_symlink())
        locale = lib / "locales/en-US.pak"
        locale.write_text("new")
        os.utime(locale, (1, 1))
        self.build("two", CANOPY_CEF_PREFIX=second)
        self.assertEqual((self.runtime / "locales/en-US.pak").read_text(), "new")
        self.build("system")

    def test_invalid_override_preserves_runtime(self):
        self.package(self.system, "system")
        self.build("system")
        local = self.root / "local"
        self.build("system", "absolute", CANOPY_CEF_PREFIX="local")
        self.build("system", "Expected CEF", CANOPY_CEF_PREFIX=local)
        header = self.package(local, "local")
        (local / "lib/cef/icudtl.dat").unlink()
        self.build("system", "icudtl.dat", CANOPY_CEF_PREFIX=local)
        header.write_text(header.read_text().replace(self.version, self.version + "0"))
        self.build("system", "Expected CEF", CANOPY_CEF_PREFIX=local)
