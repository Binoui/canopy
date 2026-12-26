import unittest

from ci_scope import checks


class ScopeTests(unittest.TestCase):
    def test_desktop_and_site_changes(self):
        self.assertEqual(checks(["desktop/src/app.rs", "site/index.html", "docs/index.md"]),
                         (False, False))

    def test_android_uses_the_shared_core_and_desktop_tests_use_the_server(self):
        for path in ["src/browser.rs", "android/app/src/main/Activity.kt"]:
            self.assertEqual(checks([path]), (True, False))
        self.assertEqual(checks(["server/src/main.rs"]), (False, True))
        self.assertEqual(checks(["server/src/main.rs", "src/browser.rs"]), (True, True))

    def test_shared_and_unrecognized_paths_run_both(self):
        for path in ["Cargo.lock", "desktop/Cargo.toml", "desktop/vendor/a.rs",
                     "crates/sync-wire/src/lib.rs", ".github/workflows/ci.yml",
                     "scripts/cargo-env.sh", "another-package/lib.rs"]:
            with self.subTest(path=path):
                self.assertEqual(checks(["docs/notes.md", path]), (True, True))
