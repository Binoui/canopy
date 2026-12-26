import unittest

from ci_scope import checks


class ScopeTests(unittest.TestCase):
    def test_desktop_and_site_changes(self):
        self.assertEqual(checks(["desktop/src/app.rs", "site/index.html", "docs/index.md"]),
                         ("skip", False))

    def test_jvm_only_sources_do_not_require_the_ndk(self):
        for path in ["android/app/src/main/java/Activity.kt", "android/app/src/main/res/icon.png",
                     "android/app/src/test/java/ActivityTest.kt"]:
            self.assertEqual(checks(["README.md", path]), ("jvm", False))
            self.assertEqual(checks([path, "server/src/main.rs"]), ("jvm", True))

    def test_native_changes_always_check_both_abis(self):
        kotlin = "android/app/src/main/java/Activity.kt"
        for path in ["src/browser.rs", "android/app/src/main/jniLibs/lib.so"]:
            self.assertEqual(checks([kotlin, path]), ("native", False))
            self.assertEqual(checks([path, kotlin]), ("native", False))

    def test_server_is_independent_of_android(self):
        self.assertEqual(checks(["server/src/main.rs"]), ("skip", True))
        self.assertEqual(checks(["server/src/main.rs", "src/browser.rs"]), ("native", True))

    def test_shared_and_unrecognized_paths_run_all_checks(self):
        for path in ["Cargo.lock", "desktop/Cargo.toml", "desktop/vendor/a.rs",
                     "crates/sync-wire/src/lib.rs", ".github/workflows/ci.yml",
                     "android/core/src/lib.rs", "android/build-core.sh", "android/app/build.gradle",
                     "scripts/cargo-env.sh", "another-package/lib.rs"]:
            with self.subTest(path=path):
                self.assertEqual(checks(["docs/notes.md", path]), ("native", True))
