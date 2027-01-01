import argparse
import fcntl
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import re
import signal
import stat
import sys
import tempfile


SNAPSHOT = "local-extension.json"
DATABASES = ("forest.sqlite3", "gpui.sqlite3")
MAX_SCRIPT = 1024 * 1024
RESERVED_FDS = 16
MOUNT = "/local-extension"
BUNDLED = "--load-extension=/browsing-data"


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def unique_object(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "Duplicate JSON key.")
    return result


def read_file(directory, name, limit, *, private=False):
    fd = os.open(name, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW, dir_fd=directory)
    with os.fdopen(fd, "rb") as file:
        info = os.fstat(fd)
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1,
                f"Expected a regular file without links at {name}.")
        if private:
            require(info.st_uid == os.getuid() and not info.st_mode & 0o077,
                    "The snapshot must belong to you and be private.")
        data = file.read(limit + 1)
        require(0 < len(data) <= limit, f"Empty or oversized {name}.")
        return data.decode("utf-8")


def check_directory(path):
    require(path.resolve(strict=True) == path,
            "Use an absolute directory without symbolic links or '..'.")
    for parent in (path, *path.parents):
        if parent.name == "web":
            require(not any((parent.parent / db).is_file() for db in DATABASES),
                    "Keep profiles and extension sources outside Chromium's web directory.")


def check_profile(profile):
    check_directory(profile)
    for path, mask in [(profile, 0o022), (profile / "web", 0o077)]:
        info = path.lstat()
        require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid() and not info.st_mode & mask,
                "Use your own Canopy profile with a private web directory.")
    require(any((profile / name).is_file() and not (profile / name).is_symlink()
                for name in DATABASES), "Missing Canopy profile database.")


def valid_match(pattern):
    match = re.fullmatch(r"https?://([a-z0-9.-]{1,253})/\*", pattern)
    if not match:
        return False
    host = match[1]
    labels = host.split(".")
    if re.fullmatch(r"[0-9]+|0x[0-9a-f]*", labels[-1]):
        try:
            return str(ipaddress.IPv4Address(host)) == host
        except ValueError:
            return False
    return all(re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
               and not label.startswith("xn--") for label in labels)


def validate_manifest(manifest):
    fields = {"name", "version", "manifest_version", "content_scripts"}
    require(isinstance(manifest, dict) and set(manifest) == fields
            and type(manifest["manifest_version"]) is int and manifest["manifest_version"] == 3,
            "Expected only name, version, manifest_version 3 and content_scripts.")
    name, version = manifest["name"], manifest["version"]
    require(isinstance(name, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9 ._-]{0,74}", name)
            and name == name.strip(), "Use a short plain ASCII name.")
    require(isinstance(version, str) and re.fullmatch(r"[0-9]{1,5}(?:\.[0-9]{1,5}){0,3}", version)
            and all(int(n) <= 65535 and str(int(n)) == n for n in version.split("."))
            and any(int(n) for n in version.split(".")), "Invalid extension version.")
    groups = manifest["content_scripts"]
    require(isinstance(groups, list) and len(groups) == 1 and isinstance(groups[0], dict),
            "Use one content_scripts entry.")
    group = groups[0]
    require(group.keys() <= {"matches", "js", "css", "run_at"} and ("js" in group or "css" in group),
            "Use only matches, js, css and optional run_at.")
    require(group.get("run_at", "document_idle") in ("document_start", "document_end", "document_idle"),
            "Unsupported run_at.")
    matches = group.get("matches")
    require(isinstance(matches, list) and 1 <= len(matches) <= 16
            and all(isinstance(m, str) and valid_match(m) for m in matches)
            and len(set(matches)) == len(matches),
            "List 1 to 16 distinct exact sites such as https://example.org/*.")
    files = []
    for kind in ("js", "css"):
        if kind in group:
            paths = group[kind]
            require(isinstance(paths, list) and len(paths) == 1 and isinstance(paths[0], str)
                    and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}\." + kind, paths[0]),
                    f"Use one plain top-level .{kind} filename.")
            files.append(paths[0])
    return files


def unpack(source):
    check_directory(source)
    directory = os.open(source, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        manifest = json.loads(read_file(directory, "manifest.json", 65536), object_pairs_hook=unique_object)
        files = {name: read_file(directory, name, MAX_SCRIPT) for name in validate_manifest(manifest)}
        return {"manifest": manifest, "files": files}
    finally:
        os.close(directory)


def digest(profile, snapshot):
    data = json.dumps([str(profile), snapshot], sort_keys=True, ensure_ascii=False).encode()
    return hashlib.sha256(data).hexdigest()


def approved(profile):
    try:
        raw = read_file(None, profile / SNAPSHOT, 16 * MAX_SCRIPT, private=True)
    except FileNotFoundError:
        return None
    data = json.loads(raw, object_pairs_hook=unique_object)
    require(isinstance(data, dict) and set(data) == {"manifest", "files", "sha256"},
            "Invalid extension snapshot.")
    expected = data.pop("sha256")
    files = data["files"]
    require(isinstance(files, dict) and set(files) == set(validate_manifest(data["manifest"]))
            and all(isinstance(text, str) and 0 < len(text.encode()) <= MAX_SCRIPT
                    for text in files.values()), "Invalid script files.")
    require(expected == digest(profile, data), "Snapshot changed or belongs to another profile.")
    return data


def describe(profile, snapshot):
    manifest = snapshot["manifest"]
    print(f'{manifest["name"]} {manifest["version"]} for {ascii(str(profile))}')
    print("Snapshot SHA-256", digest(profile, snapshot))
    print("Content files and SHA-256 checksums")
    for name, text in snapshot["files"].items():
        print(" ", hashlib.sha256(text.encode()).hexdigest(), name)
    print("Top-level pages on all ports of these sites")
    for match in manifest["content_scripts"][0]["matches"]:
        print(" ", match)
    print("An extension can read and change pages, including passwords and forms,")
    print("act as you and send data elsewhere. Approve only code you trust.")
    print("Private windows are excluded.")
    print("Quit and restart Canopy to apply changes.")


def manage(args):
    parser = argparse.ArgumentParser(prog="desktop/extension", allow_abbrev=False)
    parser.add_argument("--profile", required=True, type=Path, help="absolute Canopy profile directory")
    commands = parser.add_subparsers(dest="action", required=True)
    enable = commands.add_parser("enable", help="review and approve a snapshot")
    enable.add_argument("source", type=Path, help="directory containing manifest.json")
    commands.add_parser("disable", help="remove the approved snapshot")
    commands.add_parser("status", help="show the setting for the next launch")
    options = parser.parse_args(args)
    profile = options.profile
    check_profile(profile)
    path = profile / SNAPSHOT
    if options.action == "disable":
        path.unlink(missing_ok=True)
        print("Disabled. Quit and restart Canopy to stop any running copy.")
    elif options.action == "status":
        try:
            snapshot = approved(profile)
        except (ValueError, OSError, RuntimeError) as error:
            sys.exit("Disabled. Cannot load the saved snapshot. " + ascii(str(error)))
        if snapshot is None:
            print("Disabled.")
        else:
            print("Enabled for the next launch.")
            describe(profile, snapshot)
    else:
        source = options.source.absolute()
        snapshot = unpack(source)
        print("Source", ascii(str(source)))
        describe(profile, snapshot)
        print("Type enable to replace any previous approval, or press Enter to cancel.", flush=True)
        if sys.stdin.readline().rstrip("\n") != "enable":
            sys.exit("Cancelled. No changes.")
        snapshot["sha256"] = digest(profile, snapshot)
        file = tempfile.NamedTemporaryFile(dir=profile, delete=False)
        try:
            with file:
                file.write(json.dumps(snapshot, ensure_ascii=False).encode())
            os.replace(file.name, path)
        finally:
            Path(file.name).unlink(missing_ok=True)
        print("Enabled. Quit and restart Canopy.")


def sandbox(args):
    profile = Path(os.environ["CANOPY_WEB_DIR"]).parent
    descriptors = []
    try:
        check_profile(profile)
        snapshot = approved(profile)
        if snapshot:
            files = {"manifest.json": json.dumps(snapshot["manifest"]), **snapshot["files"]}
            mounts = ["--tmpfs", MOUNT]
            for name, text in files.items():
                with os.fdopen(os.memfd_create("canopy-extension"), "w+b") as file:
                    file.write(text.encode())
                    file.seek(0)
                    fd = fcntl.fcntl(file, fcntl.F_DUPFD_CLOEXEC, RESERVED_FDS)
                descriptors.append(fd)
                mounts.extend(["--file", str(fd), f"{MOUNT}/{name}"])
            for fd in descriptors:
                os.set_inheritable(fd, True)
            args[args.index(BUNDLED)] = BUNDLED + "," + MOUNT
            args[1:1] = [*mounts, "--remount-ro", MOUNT]
    except (ValueError, OSError, RuntimeError) as error:
        for fd in descriptors:
            os.close(fd)
        print("Skipping local extension.", ascii(str(error)), file=sys.stderr)
    signal.signal(signal.SIGPIPE, signal.SIG_DFL)
    os.execv("linux/sandbox", ["linux/sandbox", *args])


if __name__ == "__main__":
    if sys.argv[1] == "manage":
        try:
            manage(sys.argv[2:])
        except (ValueError, OSError, RuntimeError) as error:
            sys.exit("Refused. " + ascii(str(error)))
    else:
        sandbox(sys.argv[1:])
