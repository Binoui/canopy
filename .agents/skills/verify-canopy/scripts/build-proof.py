import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[4]
PROOFS = ROOT / ".cache/verify/builds"
CEF = ROOT / "desktop/target/cef/runtime/cef-page"


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def source_id():
    paths = subprocess.check_output([
        "git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--",
        "Cargo.*", "build.rs", "rust-toolchain*", ".cargo", "assets", "src", "crates",
        "desktop/Cargo.toml", "desktop/build.rs", "desktop/src", "desktop/cef", "desktop/vendor",
    ], cwd=ROOT)
    tree = hashlib.sha256()
    for name in sorted(paths.split(b"\0")[:-1]):
        path = ROOT / os.fsdecode(name)
        if path.is_file():
            tree.update(name + b"\0" + digest(path).encode())
    return tree.hexdigest()


def build(name, profile):
    args = ["cargo", "build", "--locked", "--quiet", "--message-format=json-render-diagnostics", "--bin", name]
    if name == "canopy-gtk":
        args.extend(["-p", "canopy", "--features", "desktop"])
    else:
        args.extend(["-p", "canopy-desktop"])
    if profile == "release":
        args.append("--release")
    messages = subprocess.check_output(args, cwd=ROOT)
    for line in messages.splitlines():
        event = json.loads(line)
        if event.get("executable") and event["target"]["name"] == name:
            artifact = Path(event["executable"]).resolve()
            if not artifact.is_relative_to(Path(os.environ["CARGO_TARGET_DIR"])):
                sys.exit(f"Cargo reported an executable outside the checkout target: {artifact}")
            if name == "canopy":
                subprocess.run([ROOT / "desktop/cef/build"], stdout=sys.stderr, check=True)
            return artifact
    sys.exit(f"Cargo did not report an executable for {name}")


def prepare(run, name, profile, binary):
    if binary:
        artifact = Path(binary)
    else:
        before = source_id()
        artifact = build(name, profile)
    if not artifact.is_file() or not os.access(artifact, os.X_OK):
        sys.exit(f"No executable at {artifact}")
    sha = digest(artifact)
    receipt = PROOFS / sha
    if not binary:
        if source_id() != before:
            sys.exit("Desktop sources changed during the build. Run the verifier again.")
        proof = {
            "checkout": str(ROOT),
            "head": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
            "sources": before,
            "binary": name,
            "profile": profile,
            "sha256": sha,
            "cef": digest(CEF) if name == "canopy" else None,
        }
        PROOFS.mkdir(exist_ok=True)
        temp = PROOFS / f".{run.name}"
        temp.write_text(json.dumps(proof, indent=2) + "\n")
        temp.replace(receipt)
    if receipt.is_file():
        (run / "build.json").write_bytes(receipt.read_bytes())
    print(artifact)


def check(run, pid):
    receipt = run / "build.json"
    if not receipt.exists():
        sys.exit("No verifier build record for --bin. Launch from this checkout without --bin first.")
    proof = json.loads(receipt.read_text())
    if proof["checkout"] != str(ROOT) or proof["sources"] != source_id():
        sys.exit("The running build comes from another checkout or different desktop sources.")
    if proof["sha256"] != digest(Path("/proc") / pid / "exe"):
        sys.exit("The running executable differs from the verified build.")
    if proof["cef"] and proof["cef"] != digest(CEF):
        sys.exit("The CEF helper changed after the build.")
    print(f"ok    {proof['binary']} {proof['profile']} at {proof['head'][:12]}, SHA-256 {proof['sha256']}")


if __name__ == "__main__":
    action, directory, *args = sys.argv[1:]
    try:
        if action == "prepare":
            prepare(Path(directory), *args)
        elif action == "check":
            check(Path(directory), *args)
        else:
            sys.exit(f"Unknown build proof action: {action}")
    except (OSError, subprocess.CalledProcessError, json.JSONDecodeError) as error:
        sys.exit(str(error))
