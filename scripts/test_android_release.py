import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("android-release.sh").resolve()
PIN = "0755efbf19f0064f2aeb2af6cb020b889958cd08aedc37a2de051e444364dfc6"


class AndroidReleaseTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for directory in ("dist", "build-tools/36.1.0", "android/app"):
            (self.root / directory).mkdir(parents=True)
        (self.root / "android/app/build.gradle").write_text("versionName '0.1.0'\n")
        self.env = dict(PATH=f"{self.root}:{os.defpath}", HOME=tmp.name, ANDROID_HOME=tmp.name,
                        GITHUB_REPOSITORY="Binoui/canopy", GITHUB_REF="refs/heads/main",
                        PIN=PIN, VERSION="v0.1.0")
        self.git("init", "-q")
        for _ in range(4):
            self.git("-c", "user.name=CI", "-c", "user.email=ci@example.org",
                     "commit", "--allow-empty", "-qm", "build")
        self.env["GITHUB_SHA"] = self.git("rev-parse", "HEAD")
        self.stub("build-tools/36.1.0/apksigner", """
echo "Signer #1 certificate SHA-256 digest: $PIN"
if [[ -n ${SECOND:-} ]]; then echo "Signer #2 certificate SHA-256 digest: $SECOND"; fi
""")
        self.stub("build-tools/36.1.0/aapt2", """
echo "package: name='${PACKAGE:-dev.binoui.canopy}' versionCode='${CODE:-4}' versionName='${NAME:-0.1.0.4}'"
""")
        self.stub("gh", """
case "$1 $2" in
    "api "*/heads/main)
        if [[ -f draft && -n ${SUPERSEDED:-} ]]; then echo newer; else echo "${TIP:-$GITHUB_SHA}"; fi ;;
    "api "*/tags/android-nightly-4)
        if [[ -f published || -n ${TAG:-} ]]; then
            jq -n --arg sha "${TAG:-$GITHUB_SHA}" '[{ref:"refs/tags/android-nightly-4", object:{sha:$sha}}]'
        else
            echo '[]'
        fi ;;
    "release view")
        [[ -f draft || -f published ]] || { echo "${ERROR:-release not found}" >&2; exit 1; }
        draft=true
        [[ ! -f published ]] || draft=false
        jq -n --arg sha "$GITHUB_SHA" --argjson draft "$draft" '{
            name:"android-nightly-4", isDraft:$draft, isPrerelease:true, targetCommitish:$sha,
            assets:[{name:"canopy-android-nightly-4.apk",state:"uploaded"}]}' ;;
    "release create"|"release upload")
        [[ ! -f published && $3 == android-nightly-4 ]]
        touch draft
        cp dist/canopy-android-nightly-4.apk uploaded ;;
    "release edit")
        [[ $* == *--latest=false* && $* == *--prerelease* && -z ${STOP:-} ]]
        mv draft published ;;
    "release download") cp uploaded "${!#}" ;;
    *) exit 2 ;;
esac
""")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.root, env=self.env, text=True).strip()

    def stub(self, name, body):
        path = self.root / name
        path.write_text("#!/bin/bash\nset -eu\n" + body)
        path.chmod(0o755)

    def invoke(self, mode="publish", success=True, **env):
        (self.root / "dist/canopy.apk").write_bytes(b"new build")
        result = subprocess.run(["bash", SCRIPT, mode], cwd=self.root, env=dict(self.env, **env),
                                text=True, capture_output=True)
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)

    def test_resume_then_keep_published_bytes(self):
        self.invoke(success=False, STOP="before publishing")
        self.assertTrue((self.root / "draft").exists())
        self.invoke()
        self.assertTrue((self.root / "published").exists())
        (self.root / "uploaded").write_bytes(b"original signed bytes")
        self.invoke()
        self.invoke("promote")
        self.assertEqual((self.root / "dist/canopy-v0.1.0-android.apk").read_bytes(),
                         b"original signed bytes")

    def test_stale_and_invalid_builds_do_not_publish(self):
        self.invoke(TIP="newer")
        self.invoke(success=False, TAG="another commit")
        self.invoke(success=False, ERROR="timeout")
        self.invoke(success=False, CODE="3")
        self.invoke(success=False, PIN="wrong")
        self.invoke(success=False, SECOND="unexpected")
        self.invoke(success=False, PACKAGE="dev.binoui.canopy.debug")
        self.invoke(success=False, NAME="0.1.0.14")
        self.assertFalse((self.root / "uploaded").exists())

    def test_only_the_tested_main_commit_can_publish(self):
        self.invoke(success=False, GITHUB_REF="refs/heads/another")
        self.invoke(success=False, GITHUB_REPOSITORY="other/canopy")
        self.invoke(success=False, GITHUB_SHA=self.git("rev-parse", "HEAD~1"))
        (self.root / ".git/shallow").write_text(self.env["GITHUB_SHA"] + "\n")
        self.invoke(success=False)
        self.assertFalse((self.root / "uploaded").exists())

    def test_main_moves_after_upload(self):
        self.invoke(SUPERSEDED="yes")
        self.assertTrue((self.root / "draft").exists())
        self.assertFalse((self.root / "published").exists())
        self.invoke("promote", success=False)

    def test_promotion_requires_matching_published_tag_and_signer(self):
        self.invoke("promote", success=False)
        self.invoke()
        self.invoke("promote", success=False, TAG="another commit")
        self.invoke("promote", success=False, PIN="wrong")
