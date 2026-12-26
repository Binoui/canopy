"""Select independent PR checks. Unknown or shared inputs keep both jobs."""

from pathlib import PurePosixPath
import subprocess
import sys


def checks(paths):
    android = server = False
    for path in paths:
        if PurePosixPath(path).name in {"Cargo.toml", "Cargo.lock", "build.rs"}:
            return True, True
        if path in {"README.md", "AGENTS.md", "desktop/README.md"} or path.startswith(
            ("desktop/src/", "desktop/cef/", "desktop/check-", "docs/", "site/", "helpers/")
        ):
            continue
        if path.startswith(("src/", "tests/", "android/app/src/")):
            android = True
        elif path.startswith(("server/src/", "server/tests/")):
            server = True
        else:
            return True, True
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
        print(f"android={str(android).lower()}")
        print(f"server={str(server).lower()}")
