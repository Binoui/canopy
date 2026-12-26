"""Build the selected GTK test executables together, then give each its own X server."""

from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import tomllib


def compile_suites(names):
    command = ["cargo", "test", "--locked", "-p", "canopy", "--features", "gui-smoke",
               "--no-run", "--message-format=json-render-diagnostics"]
    for name in dict.fromkeys(names):
        command.extend(["--test", name])
    started = time.monotonic()
    result = subprocess.run(command, stdout=subprocess.PIPE, text=True)
    if result.returncode:
        sys.exit(result.returncode)
    binaries = {}
    for line in result.stdout.splitlines():
        item = json.loads(line)
        if (item["reason"] == "compiler-artifact" and "test" in item["target"]["kind"]
                and item.get("executable")):
            binaries[item["target"]["name"]] = item["executable"]
    missing = set(names) - binaries.keys()
    if missing:
        sys.exit(f"Missing GTK binaries: {sorted(missing)}")
    print(f"Built {len(binaries)} suites in {time.monotonic() - started:.2f}s", flush=True)
    return binaries


def run_suite(name, binary):
    started = time.monotonic()
    with tempfile.TemporaryDirectory(dir=os.environ["XDG_RUNTIME_DIR"], prefix="") as runtime:
        result = subprocess.run(
            ["bash", Path(__file__).with_name("gtk-display.sh"), binary],
            env=dict(os.environ, XDG_RUNTIME_DIR=runtime), stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, text=True, errors="replace")
    lines = result.stdout.splitlines()
    elapsed = time.monotonic() - started
    if result.returncode:
        detail = [line for line in lines if "MESA" not in line and "DRI3" not in line]
        print(f"FAIL  {name} ({elapsed:.2f}s)", *detail[-15:], sep="\n", flush=True)
        return False
    count = sum(line.startswith("PASS") for line in lines)
    print(f"ok    {name}: {count} PASS lines ({elapsed:.2f}s)", flush=True)
    return True


def main(names):
    jobs = os.environ.get("CANOPY_SMOKE_JOBS", "2")
    if jobs not in set("12345678"):
        sys.exit("CANOPY_SMOKE_JOBS must be 1..8")
    with open("Cargo.toml", "rb") as manifest:
        suites = [test["name"] for test in tomllib.load(manifest)["test"]
                  if test["name"].endswith("_smoke")]
    names = names or suites
    if not names or set(names) - set(suites):
        sys.exit(f"Expected GTK smoke suites, got {names}")
    binaries = compile_suites(names)
    with ThreadPoolExecutor(max_workers=int(jobs)) as pool:
        results = list(pool.map(lambda name: run_suite(name, binaries[name]), names))
    return int(not all(results))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
