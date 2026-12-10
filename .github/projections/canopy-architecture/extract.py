"""Extractor for Canopy's workspace crates, subsystems, and WebKit engine boundary."""

from pathlib import Path
import posixpath
import re
import tomllib

from projections import request, result

CRATE_ROLES = {
    "canopy": "desktop-core",
    "canopy-android": "android-bridge",
    "canopy-sync-wire": "sync-wire",
    "canopy-sync-server": "sync-server",
}

ENGINE_CRATES = ("webkit2gtk", "javascriptcore", "soup3")

ENGINE_IDENT_TO_CRATE = {
    "webkit2gtk": "webkit2gtk",
    "javascriptcore": "javascriptcore",
    "javascriptcore_rs": "javascriptcore",
    "soup": "soup3",
    "soup3": "soup3",
}

NON_IDENT_RE = re.compile(r"[^A-Za-z0-9_]+")
MOD_DECL_RE = re.compile(
    r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;"
)
FEATURE_RE = re.compile(r'feature\s*=\s*"([^"]+)"')
CFG_TEST_RE = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
IDENT_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def read_text(root: Path, rel_path: str) -> str:
    return (root / rel_path).read_text(encoding="utf-8", errors="replace")


def normalize_member_dir(member: str) -> str:
    cleaned = posixpath.normpath(member.replace("\\", "/"))
    return "." if cleaned in ("", ".") else cleaned


def member_manifest_path(member_dir: str) -> str:
    return "Cargo.toml" if member_dir == "." else f"{member_dir}/Cargo.toml"


def strip_rust_comments(source: str, blank_strings: bool = True) -> str:
    """Replace Rust comments with spaces, optionally blanking string bodies, preserving lines."""
    out = []
    i = 0
    n = len(source)
    while i < n:
        ch = source[i]
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            while i < n and source[i] != "\n":
                i += 1
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if source[i] == "/" and i + 1 < n and source[i + 1] == "*":
                    depth += 1
                    i += 2
                elif source[i] == "*" and i + 1 < n and source[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    if source[i] == "\n":
                        out.append("\n")
                    i += 1
            out.append(" ")
            continue
        if ch == "r" and (i == 0 or not (source[i - 1].isalnum() or source[i - 1] == "_")):
            j = i + 1
            while j < n and source[j] == "#":
                j += 1
            if j < n and source[j] == '"':
                hashes = j - (i + 1)
                close_seq = '"' + ("#" * hashes)
                end = source.find(close_seq, j + 1)
                if end == -1:
                    out.append(source[i:] if not blank_strings else '""' + "\n" * source[j + 1 :].count("\n"))
                    break
                if blank_strings:
                    out.append('""' + "\n" * source[j + 1 : end].count("\n"))
                else:
                    out.append(source[i : end + len(close_seq)])
                i = end + len(close_seq)
                continue
        if ch == '"':
            start = i
            i += 1
            newlines = 0
            while i < n:
                if source[i] == "\\" and i + 1 < n:
                    if source[i + 1] == "\n":
                        newlines += 1
                    i += 2
                elif source[i] == '"':
                    i += 1
                    break
                else:
                    if source[i] == "\n":
                        newlines += 1
                    i += 1
            out.append(('""' + "\n" * newlines) if blank_strings else source[start:i])
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def skip_attr(code: str, start: int) -> int:
    """Advance past a #[...] attribute starting at '#'."""
    n = len(code)
    i = start + 1
    while i < n and code[i].isspace():
        i += 1
    if i >= n or code[i] != "[":
        return start + 1
    depth = 0
    while i < n:
        if code[i] == "[":
            depth += 1
        elif code[i] == "]":
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return n


def strip_cfg_test_items(code: str) -> tuple[str, set[str]]:
    """Remove items annotated with #[cfg(test)] and report external test submodule names."""
    out = []
    test_mods: set[str] = set()
    i = 0
    n = len(code)
    while i < n:
        match = CFG_TEST_RE.match(code, i)
        if not match:
            out.append(code[i])
            i += 1
            continue

        item_start = match.end()
        while item_start < n:
            if code[item_start].isspace():
                item_start += 1
            elif code[item_start] == "#":
                item_start = skip_attr(code, item_start)
            else:
                break

        j = item_start
        brace_depth = 0
        saw_brace = False
        while j < n:
            ch = code[j]
            if ch == "{":
                brace_depth += 1
                saw_brace = True
            elif ch == "}":
                brace_depth -= 1
                if saw_brace and brace_depth <= 0:
                    j += 1
                    break
            elif ch == ";" and not saw_brace:
                j += 1
                break
            j += 1

        skipped = code[item_start:j]
        if not saw_brace:
            mod_match = MOD_DECL_RE.match(skipped)
            if mod_match:
                test_mods.add(mod_match.group(1))
        out.append("\n" * code[i:j].count("\n"))
        i = j

    return "".join(out), test_mods


def parse_lib_modules(lib_source: str) -> dict[str, str]:
    """Return {module_name: feature_gate} for top-level modules declared in src/lib.rs."""
    code, _ = strip_cfg_test_items(strip_rust_comments(lib_source, blank_strings=False))
    modules: dict[str, str] = {}
    pending_features: list[str] = []
    brace_depth = 0

    for line in code.splitlines():
        stripped = line.strip()
        if brace_depth == 0:
            if stripped.startswith("#["):
                if "cfg(" in stripped:
                    pending_features.extend(FEATURE_RE.findall(stripped))
            elif stripped:
                mod_match = MOD_DECL_RE.match(stripped)
                if mod_match:
                    name = mod_match.group(1)
                    if pending_features:
                        gate = " | ".join(sorted(set(pending_features)))
                    else:
                        gate = "core"
                    modules[name] = gate
                    pending_features = []
                elif not stripped.startswith("#"):
                    pending_features = []
        brace_depth += line.count("{") - line.count("}")

    return modules


def split_top_level(text: str, sep: str = ",") -> list[str]:
    parts = []
    depth = 0
    start = 0
    for idx, ch in enumerate(text):
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        elif ch == sep and depth == 0:
            parts.append(text[start:idx])
            start = idx + 1
    parts.append(text[start:])
    return [part.strip() for part in parts if part.strip()]


def expand_use_tree(tree: str, prefix: tuple[str, ...] = ()) -> list[tuple[str, ...]]:
    """Expand a Rust use tree into tuples of path segments."""
    tree = tree.strip()
    if not tree:
        return []
    if tree.startswith("{") and tree.endswith("}"):
        results: list[tuple[str, ...]] = []
        for branch in split_top_level(tree[1:-1]):
            results.extend(expand_use_tree(branch, prefix))
        return results

    brace_idx = tree.find("{")
    if brace_idx != -1:
        head = tree[:brace_idx].strip()
        if head.endswith("::"):
            head = head[:-2].strip()
        head_parts = tuple(seg.strip() for seg in head.split("::") if seg.strip())
        tail = tree[brace_idx:].strip()
        return expand_use_tree(tail, prefix + head_parts)

    clean = re.sub(r"\s+as\s+[A-Za-z_][A-Za-z0-9_]*$", "", tree).strip()
    segs = tuple(seg.strip() for seg in clean.split("::") if seg.strip())
    if not segs:
        return []
    return [prefix + segs]


def extract_use_paths(code: str, root_ident: str) -> list[tuple[str, ...]]:
    """Extract all `use <root_ident>::...;` paths and inline `<root_ident>::...::` paths."""
    paths: list[tuple[str, ...]] = []

    use_re = re.compile(rf"\buse\s+{re.escape(root_ident)}::")
    pos = 0
    while True:
        match = use_re.search(code, pos)
        if not match:
            break
        stmt_start = match.end()
        semi = code.find(";", stmt_start)
        if semi == -1:
            break
        paths.extend(expand_use_tree(code[stmt_start:semi]))
        pos = semi + 1

    inline_re = re.compile(
        rf"(?<!::)\b{re.escape(root_ident)}::([A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*)"
    )
    for match in inline_re.finditer(code):
        segs = tuple(match.group(1).split("::"))
        paths.append(segs)

    return paths


def scan_engine_crates(raw_source: str) -> set[str]:
    """Match tests/engine_boundary.rs whole-word non-comment scanner."""
    found: set[str] = set()
    for line in raw_source.splitlines():
        code = line.split("//", 1)[0]
        for word in NON_IDENT_RE.split(code):
            crate = ENGINE_IDENT_TO_CRATE.get(word)
            if crate:
                found.add(crate)
    return found


def owner_subsystem(
    rel_path: str,
    lib_modules: dict[str, str],
    has_engine: bool,
    has_webkit: bool,
) -> str | None:
    if rel_path == "src/lib.rs":
        return "lib"
    if not rel_path.startswith("src/") or not rel_path.endswith(".rs"):
        return None
    if has_webkit and rel_path.startswith("src/pages/engine/webkit/"):
        return "pages/engine/webkit"
    if has_engine and (
        rel_path.startswith("src/pages/engine/") or rel_path == "src/pages/engine.rs"
    ):
        return "pages/engine"
    rest = rel_path[len("src/") :]
    top = rest.split("/", 1)[0] if "/" in rest else rest[: -len(".rs")]
    if top in lib_modules:
        return top
    return None


def is_test_only_file(rel_path: str, test_mod_prefixes: set[str]) -> bool:
    for prefix in test_mod_prefixes:
        if rel_path == f"{prefix}.rs" or rel_path.startswith(f"{prefix}/"):
            return True
    return False


def collect_workspace_crates(root: Path, files_set: set[str]):
    """Parse root Cargo.toml and workspace members into entities and depends_on relationships."""
    root_manifest = tomllib.loads(read_text(root, "Cargo.toml"))
    workspace_members = root_manifest.get("workspace", {}).get("members")
    if workspace_members:
        member_dirs = sorted({normalize_member_dir(m) for m in workspace_members})
    else:
        member_dirs = ["."]

    crates_by_dir: dict[str, tuple[str, str, dict]] = {}
    crates_by_name: dict[str, str] = {}
    entities: dict[str, dict] = {}

    for member_dir in member_dirs:
        manifest_rel = member_manifest_path(member_dir)
        if manifest_rel not in files_set:
            continue
        manifest = tomllib.loads(read_text(root, manifest_rel))
        pkg = manifest.get("package")
        if not pkg or "name" not in pkg:
            continue
        pkg_name = pkg["name"]
        features = sorted(manifest.get("features", {}).keys())
        data = {
            "name": pkg_name,
            "path": member_dir,
            "role": CRATE_ROLES.get(pkg_name, "workspace-crate"),
        }
        if features:
            data["features"] = features
        entities[f"crate:{pkg_name}"] = {
            "kind": "crate",
            "label": pkg_name,
            "data": data,
            "evidence": [{"kind": "file", "source": manifest_rel}],
        }
        crates_by_dir[member_dir] = (pkg_name, manifest_rel, manifest)
        crates_by_name[pkg_name] = member_dir

    relationships: dict[str, dict] = {}
    for member_dir, (pkg_name, manifest_rel, manifest) in sorted(crates_by_dir.items()):
        dep_tables = []
        if isinstance(manifest.get("dependencies"), dict):
            dep_tables.append(manifest["dependencies"])
        for target_cfg in manifest.get("target", {}).values():
            if isinstance(target_cfg, dict) and isinstance(target_cfg.get("dependencies"), dict):
                dep_tables.append(target_cfg["dependencies"])

        for dep_table in dep_tables:
            for dep_key, dep_spec in sorted(dep_table.items()):
                if not isinstance(dep_spec, dict) or "path" not in dep_spec:
                    continue
                target_dir = normalize_member_dir(
                    posixpath.join(member_dir, dep_spec["path"])
                )
                target_entry = crates_by_dir.get(target_dir)
                target_name = (
                    target_entry[0]
                    if target_entry
                    else dep_spec.get("package", dep_key)
                )
                if target_name not in crates_by_name or target_name == pkg_name:
                    continue
                rel_id = f"depends_on:{pkg_name}->{target_name}"
                rel_entry = relationships.setdefault(
                    rel_id,
                    {
                        "kind": "depends_on",
                        "from": f"crate:{pkg_name}",
                        "to": f"crate:{target_name}",
                        "evidence": [{"kind": "file", "source": manifest_rel}],
                    },
                )
                dep_features = dep_spec.get("features")
                if isinstance(dep_features, list) and dep_features:
                    existing = set(rel_entry.get("data", {}).get("features", []))
                    existing.update(str(f) for f in dep_features)
                    rel_entry["data"] = {"features": sorted(existing)}

    return entities, relationships


def main() -> None:
    if not request.subject_exists("Cargo.toml"):
        result()
        return

    root = Path(request.root)
    files = sorted(request.files())
    files_set = set(files)

    entities, relationships = collect_workspace_crates(root, files_set)

    # Engine entities tracked by tests/engine_boundary.rs.
    engine_evidence = [{"kind": "file", "source": "Cargo.toml"}]
    for engine_name in ENGINE_CRATES:
        entities[f"engine:{engine_name}"] = {
            "kind": "engine",
            "label": engine_name,
            "data": {
                "name": engine_name,
                "path": f"external/{engine_name}",
            },
            "evidence": engine_evidence,
        }

    lib_modules: dict[str, str] = {}
    if "src/lib.rs" in files_set:
        lib_modules = parse_lib_modules(read_text(root, "src/lib.rs"))
        entities["subsystem:lib"] = {
            "kind": "subsystem",
            "label": "lib",
            "data": {
                "name": "lib",
                "path": "src/lib.rs",
                "featureGate": "core",
            },
            "evidence": [{"kind": "file", "source": "src/lib.rs"}],
        }

    for mod_name, gate in sorted(lib_modules.items()):
        mod_dir_entry = f"src/{mod_name}/mod.rs"
        mod_file_entry = f"src/{mod_name}.rs"
        evidence = [{"kind": "file", "source": "src/lib.rs"}]
        if mod_dir_entry in files_set:
            sub_path = f"src/{mod_name}/"
            evidence.append({"kind": "file", "source": mod_dir_entry})
        elif mod_file_entry in files_set:
            sub_path = mod_file_entry
            evidence.append({"kind": "file", "source": mod_file_entry})
        else:
            sub_path = f"src/{mod_name}/"

        entities[f"subsystem:{mod_name}"] = {
            "kind": "subsystem",
            "label": mod_name,
            "data": {
                "name": mod_name,
                "path": sub_path,
                "featureGate": gate,
            },
            "evidence": evidence,
        }

    has_engine = any(
        f.startswith("src/pages/engine/") or f == "src/pages/engine.rs" for f in files
    )
    has_webkit = any(f.startswith("src/pages/engine/webkit/") for f in files)
    pages_gate = lib_modules.get("pages", "desktop")

    if has_engine:
        engine_entry = (
            "src/pages/engine/mod.rs"
            if "src/pages/engine/mod.rs" in files_set
            else "src/pages/engine.rs"
        )
        engine_ev = (
            [{"kind": "file", "source": engine_entry}]
            if engine_entry in files_set
            else [{"kind": "file", "source": "src/pages/mod.rs"}]
        )
        entities["subsystem:pages/engine"] = {
            "kind": "subsystem",
            "label": "pages/engine",
            "data": {
                "name": "pages/engine",
                "path": "src/pages/engine/",
                "featureGate": pages_gate,
            },
            "evidence": engine_ev,
        }

    if has_webkit:
        webkit_entry = "src/pages/engine/webkit/mod.rs"
        webkit_ev = (
            [{"kind": "file", "source": webkit_entry}]
            if webkit_entry in files_set
            else [{"kind": "file", "source": "src/pages/engine/mod.rs"}]
        )
        entities["subsystem:pages/engine/webkit"] = {
            "kind": "subsystem",
            "label": "pages/engine/webkit",
            "data": {
                "name": "pages/engine/webkit",
                "path": "src/pages/engine/webkit/",
                "featureGate": pages_gate,
            },
            "evidence": webkit_ev,
        }

    # First pass on src/**/*.rs: strip comments and #[cfg(test)] items, and discover
    # external #[cfg(test)] mod <name>; files so their imports do not pollute architecture edges.
    src_rs_files = [f for f in files if f.startswith("src/") and f.endswith(".rs")]
    cleaned_src: dict[str, str] = {}
    test_mod_prefixes: set[str] = set()
    uses_engine_evidence: dict[tuple[str, str], set[str]] = {}

    for rel_path in src_rs_files:
        raw = read_text(root, rel_path)
        owner = owner_subsystem(rel_path, lib_modules, has_engine, has_webkit)

        # Engine boundary scan covers all non-comment lines in src/, matching tests/engine_boundary.rs.
        if owner is not None:
            for engine_name in scan_engine_crates(raw):
                uses_engine_evidence.setdefault((owner, engine_name), set()).add(rel_path)

        no_comments = strip_rust_comments(raw, blank_strings=True)
        non_test, test_mods = strip_cfg_test_items(no_comments)
        cleaned_src[rel_path] = non_test
        if test_mods:
            parent_dir = posixpath.dirname(rel_path)
            stem = posixpath.basename(rel_path)[: -len(".rs")]
            base_dir = (
                parent_dir
                if stem in ("mod", "lib", "main")
                else posixpath.join(parent_dir, stem)
            )
            for mod_name in test_mods:
                test_mod_prefixes.add(posixpath.join(base_dir, mod_name))

    # Second pass: subsystem -> subsystem imports (non-test code only).
    imports_evidence: dict[tuple[str, str], set[str]] = {}
    for rel_path, code in cleaned_src.items():
        if is_test_only_file(rel_path, test_mod_prefixes):
            continue
        src_sub = owner_subsystem(rel_path, lib_modules, has_engine, has_webkit)
        if src_sub is None:
            continue

        targets: set[str] = set()
        for segs in extract_use_paths(code, "crate"):
            first = segs[0]
            if first == "pages" and has_engine and len(segs) >= 2 and segs[1] == "engine":
                targets.add("pages/engine")
            elif first in lib_modules:
                targets.add(first)

        if src_sub == "pages" and has_engine:
            if re.search(r"\bengine::|\bmod\s+engine\s*;", code):
                targets.add("pages/engine")
        if src_sub == "pages/engine" and has_webkit:
            if re.search(r"\bmod\s+webkit\s*;|\bwebkit::", code):
                targets.add("pages/engine/webkit")

        targets.discard(src_sub)
        for dst_sub in targets:
            if f"subsystem:{dst_sub}" in entities:
                imports_evidence.setdefault((src_sub, dst_sub), set()).add(rel_path)

    for (src_sub, dst_sub), ev_files in sorted(imports_evidence.items()):
        relationships[f"imports:{src_sub}->{dst_sub}"] = {
            "kind": "imports",
            "from": f"subsystem:{src_sub}",
            "to": f"subsystem:{dst_sub}",
            "evidence": [{"kind": "file", "source": p} for p in sorted(ev_files)],
        }

    for (src_sub, engine_name), ev_files in sorted(uses_engine_evidence.items()):
        relationships[f"uses_engine:{src_sub}->{engine_name}"] = {
            "kind": "uses_engine",
            "from": f"subsystem:{src_sub}",
            "to": f"engine:{engine_name}",
            "evidence": [{"kind": "file", "source": p} for p in sorted(ev_files)],
        }

    # Android bridge: crate:canopy-android -> subsystem:<name>
    if "crate:canopy-android" in entities:
        android_rs_files = [
            f
            for f in files
            if f.startswith("android/core/src/") and f.endswith(".rs")
        ]
        bridges_evidence: dict[str, set[str]] = {}
        for rel_path in android_rs_files:
            raw = read_text(root, rel_path)
            non_test, _ = strip_cfg_test_items(strip_rust_comments(raw, blank_strings=True))
            for segs in extract_use_paths(non_test, "canopy"):
                target = segs[0]
                if f"subsystem:{target}" in entities:
                    bridges_evidence.setdefault(target, set()).add(rel_path)

        for target, ev_files in sorted(bridges_evidence.items()):
            relationships[f"bridges:canopy-android->{target}"] = {
                "kind": "bridges",
                "from": "crate:canopy-android",
                "to": f"subsystem:{target}",
                "evidence": [{"kind": "file", "source": p} for p in sorted(ev_files)],
            }

    result(schema="architecture/v0", entities=entities, relationships=relationships)


if __name__ == "__main__":
    main()
