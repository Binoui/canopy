"""Select PR checks. Unknown or shared inputs keep all checks."""

from pathlib import PurePosixPath
import subprocess
import sys


def checks(paths):
    android = "skip"
    server = False
    for path in paths:
        if PurePosixPath(path).name in {"Cargo.toml", "Cargo.lock", "build.rs"}:
            return "native", True
        if path in {"README.md", "AGENTS.md", "desktop/README.md"} or path.startswith(
            ("desktop/src/", "desktop/cef/", "desktop/check-", "docs/", "site/", "helpers/")
        ):
            continue
        if path.startswith(("android/app/src/main/java/", "android/app/src/main/res/",
                            "android/app/src/test/java/")):
            if android == "skip":
                android = "jvm"
        elif path.startswith(("src/", "tests/", "android/app/src/")):
            android = "native"
        elif path.startswith(("server/src/", "server/tests/")):
            server = True
        else:
            return "native", True
    return android, server


if __name__ == "__main__":
    # Compare the exact merge tree being tested with its base, including both
    # sides of renames. A missing base or failed diff must never skip a job.
    diff = subprocess.run(
        ["git", "diff", "--no-renames", "--name-only", "-z", sys.argv[1], "HEAD", "--"],
        stdout=subprocess.PIPE,
    )
    if diff.returncode == 0 and diff.stdout:
        paths = diff.stdout.decode(errors="surrogateescape").split("\0")[:-1]
        android, server = checks(paths)
        print(f"android={android}")
        print(f"server={str(server).lower()}")
