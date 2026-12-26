import os
from pathlib import Path
import select
import shutil
import subprocess
import sys
import tempfile
import unittest


REPO = Path(__file__).resolve().parents[1]
DESKTOP = Path(".agents/skills/verify-canopy/scripts")
ANDROID = Path(".agents/skills/verify-canopy-android/scripts/canopy-android-verify")


def executable(path, commands):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/bash\nset -eu\n" + commands)
    path.chmod(0o755)


class VerifierTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.root = self.home / "a checkout" / "canopy"
        self.root.mkdir(parents=True)
        self.env = {"HOME": str(self.home), "PATH": f"{self.home}:{os.defpath}"}
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
        subprocess.run(["git", "-c", "user.name=Verifier", "-c", "user.email=test@example.org",
                        "commit", "-qm", "base", "--allow-empty"], cwd=self.root, check=True)
        for file in ("scripts/cargo-env.sh", DESKTOP / "canopy-verify", DESKTOP / "check.sh",
                     DESKTOP / "build-proof.py", ANDROID):
            dest = self.root / file
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(REPO / file, dest)

    def test_same_basename_never_shares_cargo_outputs(self):
        other = self.home / "other" / "canopy"
        other.mkdir(parents=True)
        command = ['bash', '-ec', 'source scripts/cargo-env.sh; canopy_cargo_env "$1" "$2"; '
                   'echo "$CARGO_TARGET_DIR"', 'verify']
        for root in (self.root, other):
            for platform, target in (("host", "target"), ("android", "target/android")):
                result = subprocess.check_output([*command, root, platform], cwd=self.root,
                                                 env=self.env, text=True)
                self.assertEqual(result.strip(), str(root / target))
        for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"):
            env = dict(self.env, **{key: str(other / "target")})
            for entry in ([ANDROID, "test"], [DESKTOP / "canopy-verify", "launch"],
                          [DESKTOP / "check.sh", self.root, "tabs_smoke"]):
                result = subprocess.run(entry, cwd=self.root, env=env, capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(key, result.stderr)
        (self.root / "target").symlink_to(other / "target")
        denied = subprocess.run([*command, self.root, "host"], cwd=self.root, env=self.env,
                                capture_output=True, text=True)
        self.assertNotEqual(denied.returncode, 0)
        self.assertIn("symlink", denied.stderr)

    def test_android_native_check_preserves_jvm_test_options(self):
        executable(self.root / "android/gradlew", 'printf "%s\\n" "${@:4}"')
        for options, tasks in [([], []), (["--jni"], [":app:buildCanopyLibraries"])]:
            result = subprocess.check_output(
                [ANDROID, "test", *options, "--tests", "*Example", "--rerun"],
                cwd=self.root, env=self.env, text=True)
            self.assertEqual(result.splitlines(),
                             [":app:testDebugUnitTest", "--tests", "*Example", "--rerun", *tasks])

    def test_android_cleanup_leaves_sibling_job_running(self):
        executable(self.home / ".local/share/android-build/jdk-21/bin/java", "exit 0")
        executable(self.home / "Android/Sdk/platform-tools/adb", """
if [[ $1 == devices ]]; then
    printf 'List of devices attached\\nemulator-5554 device\\nemulator-5556 device\\n'
else
    echo "$2"
fi
""")
        executable(self.root / "android/gradlew", """
echo "$@" >> "$HOME/gradle-calls"
[[ -x $JAVA_HOME/bin/java && $CARGO_TARGET_DIR == "$PWD/target/android" ]]
[[ $1 == --no-daemon && $4 == :app:testDebugUnitTest ]]
echo ready
read -r finish
""")
        one = dict(self.env, CANOPY_ANDROID_RUN="first")
        two = dict(self.env, CANOPY_ANDROID_RUN="second")
        jobs = self.root / ".cache/verify-android/jobs"
        for env, serial in ((one, "emulator-5554"), (two, "emulator-5556")):
            subprocess.run([ANDROID, "target", serial], env=env, cwd=self.root,
                           stdout=subprocess.PIPE, check=True)
        with subprocess.Popen([ANDROID, "test"], env=two, cwd=self.root,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as test:
            try:
                self.assertTrue(select.select([test.stdout], [], [], 5)[0])
                self.assertEqual(test.stdout.readline().strip(), "ready")
                subprocess.run([ANDROID, "cleanup"], env=one, cwd=self.root, check=True,
                               stdout=subprocess.PIPE, timeout=5)
                self.assertFalse((jobs / "first/current").exists())
                self.assertIn("emulator-5556", (jobs / "second/current").read_text())
                self.assertIsNone(test.poll())
            finally:
                test.communicate("finish\n", timeout=5)
            self.assertEqual(test.returncode, 0)
        subprocess.run([ANDROID, "cleanup"], env=two, cwd=self.root, check=True,
                       stdout=subprocess.PIPE, timeout=5)
        self.assertEqual(len((self.home / "gradle-calls").read_text().splitlines()), 1)
        self.assertFalse((jobs / "second/current").exists())

    def test_failed_launch_leaves_an_existing_session_alone(self):
        state = self.root / ".cache/verify"
        state.mkdir(parents=True)
        current = state / "current"
        current.write_text("another run")
        command = [DESKTOP / "canopy-verify", "run", "--bin", self.root / "missing", "--", "true"]
        result = subprocess.run(command, cwd=self.root, env=self.env, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("No executable", result.stderr)
        self.assertEqual(current.read_text(), "another run")
        self.assertEqual(list((self.home / ".cache/canopy-test-rt").iterdir()), [])

    def test_changed_sources_or_binary_fail_even_with_matching_timestamps(self):
        run = self.root / ".cache/verify/run"
        run.mkdir(parents=True)
        source = self.root / "src/lib.rs"
        source.parent.mkdir()
        source.write_text("before")
        env = dict(self.env, CARGO_TARGET_DIR=str(self.root / "target"))
        executable(self.home / "cargo", """
mkdir -p target/debug
cp /bin/sleep target/debug/canopy-gtk
printf '{"target":{"name":"canopy-gtk"},"executable":"%s/target/debug/canopy-gtk"}\\n' "$PWD"
""")
        proof = [sys.executable, "-I", self.root / DESKTOP / "build-proof.py"]
        artifact = subprocess.check_output([*proof, "prepare", run, "canopy-gtk", "debug", ""],
                                           env=env, text=True).strip()
        with subprocess.Popen([artifact, "30"]) as app:
            try:
                check = [*proof, "check", run, str(app.pid)]
                subprocess.run(check, check=True, stdout=subprocess.PIPE)
                old = source.stat()
                source.write_text("edited")
                os.utime(source, ns=(old.st_atime_ns, old.st_mtime_ns))
                os.utime(artifact)
                changed = subprocess.run(check, capture_output=True, text=True)
                self.assertNotEqual(changed.returncode, 0)
                self.assertIn("sources", changed.stderr)
                source.write_text("before")
                wrong = subprocess.run([*proof, "check", run, str(os.getpid())],
                                       capture_output=True, text=True)
                self.assertNotEqual(wrong.returncode, 0)
                self.assertIn("executable", wrong.stderr)
            finally:
                app.terminate()


if __name__ == "__main__":
    unittest.main()
