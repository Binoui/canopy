from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class JobTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        scripts = Path(tmp.name) / "scripts"
        scripts.mkdir()
        self.job = shutil.copy(Path(__file__).with_name("check-job"), scripts)

    def test_waiters_and_late_readers_get_same_failure(self):
        with subprocess.Popen([self.job, "run", "--", "sh", "-c", "read line; exit 23"],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as owner:
            record = owner.stdout.readline().strip().split(" ", 2)[2]
            with subprocess.Popen([self.job, "wait", record], stdout=subprocess.PIPE) as waiter:
                with self.assertRaises(subprocess.TimeoutExpired):
                    waiter.wait(timeout=0.15)
                owner.communicate("finish\n", timeout=5)
                self.assertEqual(waiter.wait(timeout=5), 23)
            self.assertEqual(owner.returncode, 23)
            self.assertEqual(subprocess.run([self.job, "wait", record], timeout=5).returncode, 23)
            self.assertNotIn("read line", Path(record).read_text())

    def test_incomplete_file_never_passes(self):
        record = Path(self.job).with_name("interrupted")
        record.touch()
        result = subprocess.run([self.job, "wait", record], capture_output=True, timeout=5)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"interrupted", result.stderr)
