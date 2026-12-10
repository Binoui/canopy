"""Extractor for Canopy's Android UniFFI bridge (`android/core/src/*.rs`).

Models the Rust-to-Kotlin FFI surface as `graph/v0`:
- `object:<Name>`: `#[derive(... uniffi::Object)]` stateful handles
- `method:<Owner>.<fn_name>`: `#[uniffi::export] impl <Owner>` constructors and methods
- `function:<fn_name>`: top-level `#[uniffi::export] pub fn` helpers
- `record:<Name>`: `#[derive(... uniffi::Record)]` structs with field types
- `enum:<Name>`: `#[derive(... uniffi::Enum)]` enums with variant shapes
- `error:<Name>`: `#[derive(... uniffi::Error)]` error enums (`flat` flag + variants)
- `core-module:canopy::<mod>`: `canopy::*` Rust core subsystems bridged by the FFI layer
"""

from __future__ import annotations

import os
import re
from dataclasses import dataclass, field

from projections import request, result

SRC_PREFIX = "android/core/src/"

DOMAIN_TITLES: dict[str, tuple[str, str]] = {
    "lib": ("browser", "Browser Core"),
    "discovery": ("discovery", "Discovery & Omnibox"),
    "memory": ("memory", "Reading Memory"),
    "blocking": ("blocking", "Content Blocking"),
    "vault": ("vault", "Mobile Vault"),
    "sync": ("sync", "Sync"),
    "lifecycle": ("lifecycle", "Lifecycle"),
    "maps": ("maps", "Forest Maps"),
}

_IDENT_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
_WS_RE = re.compile(r"\s+")


def domain_for_file(rel_path: str) -> tuple[str, str]:
    stem = os.path.splitext(os.path.basename(rel_path))[0]
    if stem in DOMAIN_TITLES:
        return DOMAIN_TITLES[stem]
    title = " ".join(part.capitalize() for part in stem.replace("-", "_").split("_") if part)
    return stem, title or stem


def mask_comments_and_strings(source: str) -> str:
    """Return a same-length string with comments and string/char literals replaced by spaces.

    Preserves newlines and every structural character (`{`, `}`, `(`, `)`, `[`, `]`, `;`, `,`)
    outside comments and literals so brace matching never trips on literal syntax.
    """
    out = list(source)
    n = len(source)
    i = 0
    while i < n:
        ch = source[i]
        nxt = source[i + 1] if i + 1 < n else ""

        if ch == "/" and nxt == "/":
            out[i] = " "
            out[i + 1] = " "
            i += 2
            while i < n and source[i] != "\n":
                out[i] = " "
                i += 1
            continue

        if ch == "/" and nxt == "*":
            out[i] = " "
            out[i + 1] = " "
            i += 2
            depth = 1
            while i < n and depth > 0:
                if source[i] == "/" and i + 1 < n and source[i + 1] == "*":
                    out[i] = " "
                    out[i + 1] = " "
                    i += 2
                    depth += 1
                elif source[i] == "*" and i + 1 < n and source[i + 1] == "/":
                    out[i] = " "
                    out[i + 1] = " "
                    i += 2
                    depth -= 1
                else:
                    if source[i] != "\n":
                        out[i] = " "
                    i += 1
            continue

        # Raw strings: r"...", r#"..."#, br#"..."#
        if (ch == "r" or (ch == "b" and nxt == "r")) and (
            i == 0 or not (source[i - 1].isalnum() or source[i - 1] == "_")
        ):
            j = i + (2 if ch == "b" else 1)
            hashes = 0
            while j < n and source[j] == "#":
                hashes += 1
                j += 1
            if j < n and source[j] == '"':
                for k in range(i, j + 1):
                    out[k] = " "
                j += 1
                closing = '"' + ("#" * hashes)
                end = source.find(closing, j)
                stop = n if end == -1 else end + len(closing)
                for k in range(j, stop):
                    if source[k] != "\n":
                        out[k] = " "
                i = stop
                continue

        # Normal or byte strings: "...", b"..."
        if ch == '"' or (
            ch == "b"
            and nxt == '"'
            and (i == 0 or not (source[i - 1].isalnum() or source[i - 1] == "_"))
        ):
            start = i + (2 if ch == "b" else 1)
            for k in range(i, start):
                out[k] = " "
            j = start
            while j < n:
                c = source[j]
                if c == "\\" and j + 1 < n:
                    out[j] = " "
                    if source[j + 1] != "\n":
                        out[j + 1] = " "
                    j += 2
                    continue
                if c != "\n":
                    out[j] = " "
                j += 1
                if c == '"':
                    break
            i = j
            continue

        # Char literals: 'a', '\n', '\x7f', '\u{...}', distinguished from lifetimes like 'a or '_
        if ch == "'" and i + 1 < n:
            if source[i + 1] == "\\":
                j = i + 2
                while j < n and source[j] != "'" and source[j] != "\n":
                    j += 1
                if j < n and source[j] == "'":
                    for k in range(i, j + 1):
                        out[k] = " "
                    i = j + 1
                    continue
            elif i + 2 < n and source[i + 2] == "'" and source[i + 1] != "'":
                out[i] = " "
                out[i + 1] = " "
                out[i + 2] = " "
                i += 3
                continue

        i += 1
    return "".join(out)


def find_matching(masked: str, open_idx: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    n = len(masked)
    for idx in range(open_idx, n):
        c = masked[idx]
        if c == open_ch:
            depth += 1
        elif c == close_ch:
            depth -= 1
            if depth == 0:
                return idx
    return n - 1


def split_top_level(text: str, sep: str = ",") -> list[str]:
    parts: list[str] = []
    depth_brace = 0
    depth_paren = 0
    depth_bracket = 0
    depth_angle = 0
    start = 0
    i = 0
    n = len(text)
    while i < n:
        c = text[i]
        if c == "{":
            depth_brace += 1
        elif c == "}":
            depth_brace = max(0, depth_brace - 1)
        elif c == "(":
            depth_paren += 1
        elif c == ")":
            depth_paren = max(0, depth_paren - 1)
        elif c == "[":
            depth_bracket += 1
        elif c == "]":
            depth_bracket = max(0, depth_bracket - 1)
        elif c == "<":
            depth_angle += 1
        elif c == ">" and not (i > 0 and text[i - 1] == "-"):
            depth_angle = max(0, depth_angle - 1)
        elif (
            c == sep
            and depth_brace == 0
            and depth_paren == 0
            and depth_bracket == 0
            and depth_angle == 0
        ):
            chunk = text[start:i].strip()
            if chunk:
                parts.append(chunk)
            start = i + 1
        i += 1
    tail = text[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def strip_leading_attrs(masked_chunk: str) -> str:
    s = masked_chunk.lstrip()
    while s.startswith("#["):
        end = find_matching(s, 1, "[", "]")
        s = s[end + 1 :].lstrip()
    return s


def normalize_type(raw: str) -> str:
    text = _WS_RE.sub(" ", raw.strip())
    text = re.sub(r"\s*,\s*", ", ", text)
    text = re.sub(r"\s*<\s*", "<", text)
    text = re.sub(r"\s*>\s*", ">", text)
    text = re.sub(r"\(\s+", "(", text)
    text = re.sub(r"\s+\)", ")", text)
    text = re.sub(r"\s*:\s*", ": ", text)
    text = re.sub(r"\s*->\s*", " -> ", text)
    return text.strip()


def normalize_signature(params_masked: str, ret_masked: str) -> str:
    params = []
    for raw_param in split_top_level(params_masked, ","):
        cleaned = strip_leading_attrs(raw_param).strip()
        if not cleaned:
            continue
        cleaned = re.sub(r"^mut\s+", "", cleaned)
        params.append(normalize_type(cleaned))
    param_str = ", ".join(params)
    ret = normalize_type(ret_masked)
    if ret:
        return f"({param_str}) -> {ret}"
    return f"({param_str})"


def parse_struct_fields(body_masked: str) -> dict[str, str]:
    fields: dict[str, str] = {}
    for entry in split_top_level(body_masked, ","):
        cleaned = strip_leading_attrs(entry)
        cleaned = re.sub(r"^pub(?:\s*\([^)]*\))?\s+", "", cleaned).strip()
        if ":" not in cleaned:
            continue
        name, _, type_str = cleaned.partition(":")
        name = name.strip()
        if name:
            fields[name] = normalize_type(type_str)
    return dict(sorted(fields.items()))


def parse_enum_variants(body_masked: str) -> dict[str, str]:
    variants: dict[str, str] = {}
    for entry in split_top_level(body_masked, ","):
        cleaned = strip_leading_attrs(entry).strip()
        if not cleaned:
            continue
        match = _IDENT_RE.match(cleaned)
        if not match:
            continue
        vname = match.group(0)
        rest = cleaned[match.end() :].strip()
        if rest.startswith("{"):
            end = find_matching(rest, 0, "{", "}")
            inner = rest[1:end]
            field_pairs = []
            for fentry in split_top_level(inner, ","):
                fcleaned = strip_leading_attrs(fentry)
                if ":" in fcleaned:
                    fname, _, ftype = fcleaned.partition(":")
                    field_pairs.append(f"{fname.strip()}: {normalize_type(ftype)}")
            variants[vname] = "{ " + ", ".join(field_pairs) + " }" if field_pairs else "{}"
        elif rest.startswith("("):
            end = find_matching(rest, 0, "(", ")")
            inner = rest[1:end]
            tuple_types = [normalize_type(strip_leading_attrs(t)) for t in split_top_level(inner, ",")]
            variants[vname] = "(" + ", ".join(tuple_types) + ")"
        else:
            variants[vname] = "unit"
    return dict(sorted(variants.items()))


def is_cfg_test(attrs: list[str]) -> bool:
    for attr in attrs:
        compact = _WS_RE.sub("", attr)
        if compact == "#[cfg(test)]" or (compact.startswith("#[cfg(") and "test" in compact):
            return True
    return False


def derive_targets(attrs: list[str]) -> set[str]:
    targets: set[str] = set()
    for attr in attrs:
        compact = _WS_RE.sub("", attr)
        if compact.startswith("#[derive(") and compact.endswith(")]"):
            inner = compact[len("#[derive(") : -2]
            for part in inner.split(","):
                if part:
                    targets.add(part)
    return targets


def has_uniffi_export_plain(attrs: list[str]) -> bool:
    for attr in attrs:
        compact = _WS_RE.sub("", attr)
        if compact == "#[uniffi::export]":
            return True
    return False


def has_uniffi_constructor(attrs: list[str]) -> bool:
    for attr in attrs:
        compact = _WS_RE.sub("", attr)
        if compact == "#[uniffi::constructor]":
            return True
    return False


def has_flat_error(attrs: list[str]) -> bool:
    for attr in attrs:
        compact = _WS_RE.sub("", attr)
        if compact.startswith("#[uniffi(") and "flat_error" in compact:
            return True
    return False


def parse_canopy_use_modules(use_body: str) -> tuple[set[str], dict[str, str]]:
    """Extract top-level `canopy::<mod>` names and local module aliases from a `use canopy::...` body."""
    modules: set[str] = set()
    aliases: dict[str, str] = {}
    body = use_body.strip()
    if body.startswith("{"):
        end = find_matching(body, 0, "{", "}")
        entries = split_top_level(body[1:end], ",")
    else:
        entries = [body]

    for entry in entries:
        entry = entry.strip()
        if not entry:
            continue
        head_match = _IDENT_RE.match(entry)
        if not head_match:
            continue
        mod = head_match.group(0)
        if mod in ("self", "super", "crate"):
            continue
        modules.add(mod)
        rest = entry[head_match.end() :].strip()
        if not rest:
            aliases[mod] = mod
        elif rest.startswith("as "):
            alias_match = _IDENT_RE.match(rest[3:].strip())
            if alias_match:
                aliases[alias_match.group(0)] = mod
        elif rest.startswith("::{"):
            end = find_matching(rest, 2, "{", "}")
            for sub in split_top_level(rest[3:end], ","):
                sub = sub.strip()
                if sub == "self":
                    aliases[mod] = mod
                elif sub.startswith("self as "):
                    alias_match = _IDENT_RE.match(sub[len("self as ") :].strip())
                    if alias_match:
                        aliases[alias_match.group(0)] = mod
    return modules, aliases


def extract_canopy_mods_from_code(masked_code: str, aliases: dict[str, str]) -> set[str]:
    found: set[str] = set()
    for match in re.finditer(r"\bcanopy::([A-Za-z_][A-Za-z0-9_]*)::", masked_code):
        found.add(match.group(1))
    for alias, mod in aliases.items():
        if re.search(rf"\b{re.escape(alias)}::", masked_code):
            found.add(mod)
    return found


@dataclass
class ParsedMethod:
    owner: str
    name: str
    role: str
    signature: str
    rel_path: str
    domain: str
    domain_title: str


@dataclass
class ParsedFunction:
    name: str
    signature: str
    body_masked: str
    rel_path: str
    domain: str
    domain_title: str


@dataclass
class ParsedFile:
    rel_path: str
    domain: str
    domain_title: str
    objects: list[str] = field(default_factory=list)
    impl_owners: set[str] = field(default_factory=set)
    methods: list[ParsedMethod] = field(default_factory=list)
    functions: list[ParsedFunction] = field(default_factory=list)
    records: list[tuple[str, dict[str, str]]] = field(default_factory=list)
    enums: list[tuple[str, dict[str, str]]] = field(default_factory=list)
    errors: list[tuple[str, bool, dict[str, str]]] = field(default_factory=list)
    imported_mods: set[str] = field(default_factory=set)
    mod_aliases: dict[str, str] = field(default_factory=dict)
    non_fn_code_chunks: list[str] = field(default_factory=list)


def parse_impl_methods(
    body_masked: str, owner: str, rel_path: str, domain: str, domain_title: str
) -> list[ParsedMethod]:
    methods: list[ParsedMethod] = []
    n = len(body_masked)
    i = 0
    attrs: list[str] = []

    while i < n:
        while i < n and body_masked[i].isspace():
            i += 1
        if i >= n:
            break

        if body_masked[i] == "#" and i + 1 < n and body_masked[i + 1] == "[":
            end = find_matching(body_masked, i + 1, "[", "]")
            attrs.append(body_masked[i : end + 1])
            i = end + 1
            continue

        # Parse an item inside the impl block
        start = i
        match = re.match(
            r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^>]*>)?\s*\(",
            body_masked[i:],
        )
        if match:
            fn_name = match.group(1)
            is_pub = body_masked[i:].lstrip().startswith("pub")
            paren_open = i + match.end() - 1
            paren_close = find_matching(body_masked, paren_open, "(", ")")
            params_masked = body_masked[paren_open + 1 : paren_close]
            # Find opening brace of fn body
            brace_open = body_masked.find("{", paren_close + 1)
            if brace_open == -1:
                break
            ret_section = body_masked[paren_close + 1 : brace_open]
            ret_section = re.split(r"\bwhere\b", ret_section, maxsplit=1)[0].strip()
            ret_masked = ret_section[2:].strip() if ret_section.startswith("->") else ""
            brace_close = find_matching(body_masked, brace_open, "{", "}")
            if is_pub and not is_cfg_test(attrs):
                role = "constructor" if has_uniffi_constructor(attrs) else "method"
                methods.append(
                    ParsedMethod(
                        owner=owner,
                        name=fn_name,
                        role=role,
                        signature=normalize_signature(params_masked, ret_masked),
                        rel_path=rel_path,
                        domain=domain,
                        domain_title=domain_title,
                    )
                )
            attrs = []
            i = brace_close + 1
            continue

        # Skip any other impl item (const, type, macro)
        attrs = []
        while i < n and body_masked[i] not in ";{":
            i += 1
        if i < n and body_masked[i] == "{":
            i = find_matching(body_masked, i, "{", "}") + 1
        elif i < n:
            i += 1
        if i == start:
            i += 1

    return methods


def parse_rust_file(rel_path: str, source: str) -> ParsedFile:
    domain, domain_title = domain_for_file(rel_path)
    parsed = ParsedFile(rel_path=rel_path, domain=domain, domain_title=domain_title)
    masked = mask_comments_and_strings(source)
    n = len(masked)
    i = 0
    attrs: list[str] = []

    while i < n:
        while i < n and masked[i].isspace():
            i += 1
        if i >= n:
            break

        # Inner attribute #![...]
        if masked[i : i + 2] == "#!":
            if i + 2 < n and masked[i + 2] == "[":
                i = find_matching(masked, i + 2, "[", "]") + 1
                continue

        # Outer attribute #[...]
        if masked[i : i + 2] == "#[":
            end = find_matching(masked, i + 1, "[", "]")
            attrs.append(masked[i : end + 1])
            i = end + 1
            continue

        item_start = i
        rest = masked[i:]

        # `use ...;`
        use_match = re.match(r"(?:pub(?:\s*\([^)]*\))?\s+)?use\s+", rest)
        if use_match:
            semi = masked.find(";", i)
            end = n if semi == -1 else semi + 1
            if not is_cfg_test(attrs):
                use_expr = masked[i + use_match.end() : end - 1].strip()
                if use_expr.startswith("canopy::"):
                    mods, aliases = parse_canopy_use_modules(use_expr[len("canopy::") :])
                    parsed.imported_mods.update(mods)
                    parsed.mod_aliases.update(aliases)
            attrs = []
            i = end
            continue

        # `mod ... { ... }` or `mod ...;`
        mod_match = re.match(r"(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*([;{])", rest)
        if mod_match:
            delim_pos = i + mod_match.end() - 1
            if mod_match.group(1) == "{":
                end = find_matching(masked, delim_pos, "{", "}") + 1
            else:
                end = delim_pos + 1
            if not is_cfg_test(attrs):
                parsed.non_fn_code_chunks.append(masked[item_start:end])
            attrs = []
            i = end
            continue

        # `struct Name ...`
        struct_match = re.match(
            r"(?:pub(?:\s*\([^)]*\))?\s+)?struct\s+([A-Za-z_][A-Za-z0-9_]*)\b", rest
        )
        if struct_match:
            name = struct_match.group(1)
            j = i + struct_match.end()
            while j < n and masked[j] not in "{(;":
                j += 1
            if j < n and masked[j] == "{":
                close = find_matching(masked, j, "{", "}")
                body = masked[j + 1 : close]
                end = close + 1
            elif j < n and masked[j] == "(":
                close = find_matching(masked, j, "(", ")")
                semi = masked.find(";", close + 1)
                body = ""
                end = n if semi == -1 else semi + 1
            else:
                body = ""
                end = min(n, j + 1)
            if not is_cfg_test(attrs):
                parsed.non_fn_code_chunks.append(masked[item_start:end])
                derives = derive_targets(attrs)
                if "uniffi::Object" in derives:
                    parsed.objects.append(name)
                if "uniffi::Record" in derives:
                    parsed.records.append((name, parse_struct_fields(body)))
            attrs = []
            i = end
            continue

        # `enum Name { ... }`
        enum_match = re.match(
            r"(?:pub(?:\s*\([^)]*\))?\s+)?enum\s+([A-Za-z_][A-Za-z0-9_]*)\b", rest
        )
        if enum_match:
            name = enum_match.group(1)
            brace_open = masked.find("{", i + enum_match.end())
            if brace_open == -1:
                break
            brace_close = find_matching(masked, brace_open, "{", "}")
            body = masked[brace_open + 1 : brace_close]
            end = brace_close + 1
            if not is_cfg_test(attrs):
                parsed.non_fn_code_chunks.append(masked[item_start:end])
                derives = derive_targets(attrs)
                if "uniffi::Error" in derives:
                    parsed.errors.append((name, has_flat_error(attrs), parse_enum_variants(body)))
                elif "uniffi::Enum" in derives:
                    parsed.enums.append((name, parse_enum_variants(body)))
            attrs = []
            i = end
            continue

        # `impl ... { ... }`
        impl_match = re.match(r"(?:unsafe\s+)?impl\b", rest)
        if impl_match:
            brace_open = masked.find("{", i + impl_match.end())
            if brace_open == -1:
                break
            header = masked[i + impl_match.end() : brace_open].strip()
            brace_close = find_matching(masked, brace_open, "{", "}")
            body = masked[brace_open + 1 : brace_close]
            end = brace_close + 1
            if not is_cfg_test(attrs):
                parsed.non_fn_code_chunks.append(masked[item_start:end])
                if has_uniffi_export_plain(attrs) and " for " not in header:
                    owner_match = _IDENT_RE.match(header)
                    if owner_match:
                        owner = owner_match.group(0)
                        parsed.impl_owners.add(owner)
                        parsed.methods.extend(
                            parse_impl_methods(body, owner, rel_path, domain, domain_title)
                        )
            attrs = []
            i = end
            continue

        # Top-level `fn name(...) -> ... { ... }`
        fn_match = re.match(
            r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^>]*>)?\s*\(",
            rest,
        )
        if fn_match:
            fn_name = fn_match.group(1)
            is_pub = rest.startswith("pub")
            paren_open = i + fn_match.end() - 1
            paren_close = find_matching(masked, paren_open, "(", ")")
            params_masked = masked[paren_open + 1 : paren_close]
            brace_open = masked.find("{", paren_close + 1)
            if brace_open == -1:
                break
            ret_section = masked[paren_close + 1 : brace_open]
            ret_section = re.split(r"\bwhere\b", ret_section, maxsplit=1)[0].strip()
            ret_masked = ret_section[2:].strip() if ret_section.startswith("->") else ""
            brace_close = find_matching(masked, brace_open, "{", "}")
            body = masked[brace_open + 1 : brace_close]
            end = brace_close + 1
            if not is_cfg_test(attrs):
                if is_pub and has_uniffi_export_plain(attrs):
                    parsed.functions.append(
                        ParsedFunction(
                            name=fn_name,
                            signature=normalize_signature(params_masked, ret_masked),
                            body_masked=body,
                            rel_path=rel_path,
                            domain=domain,
                            domain_title=domain_title,
                        )
                    )
                else:
                    parsed.non_fn_code_chunks.append(masked[item_start:end])
            attrs = []
            i = end
            continue

        # Any other top-level item (trait, const, static, type, macro invocation)
        j = i
        while j < n and masked[j] not in ";{":
            j += 1
        if j < n and masked[j] == "{":
            end = find_matching(masked, j, "{", "}") + 1
        elif j < n:
            end = j + 1
        else:
            end = n
        if not is_cfg_test(attrs):
            parsed.non_fn_code_chunks.append(masked[item_start:end])
        attrs = []
        i = end if end > item_start else item_start + 1

    return parsed


def main() -> None:
    if not request.subject_matches("android/core/src/*.rs"):
        result()
        return

    src_files = [
        rel
        for rel in request.files()
        if rel.startswith(SRC_PREFIX)
        and rel.endswith(".rs")
        and "/" not in rel[len(SRC_PREFIX) :]
    ]

    parsed_files: list[ParsedFile] = []
    for rel in src_files:
        full_path = os.path.join(request.root, rel)
        with open(full_path, encoding="utf-8") as handle:
            parsed_files.append(parse_rust_file(rel, handle.read()))

    entities: dict[str, dict] = {}
    relationships: dict[str, dict] = {}

    # Track core-module evidence and incoming bridges so every core-module has edges
    core_module_files: dict[str, set[str]] = {}
    core_module_bridged: set[str] = set()

    for pf in parsed_files:
        for obj_name in pf.objects:
            entities[f"object:{obj_name}"] = {
                "kind": "object",
                "label": obj_name,
                "data": {
                    "domain": pf.domain,
                    "domainTitle": pf.domain_title,
                    "moduleFile": pf.rel_path,
                },
                "evidence": [{"kind": "file", "source": pf.rel_path}],
            }

        for method in pf.methods:
            method_id = f"method:{method.owner}.{method.name}"
            entities[method_id] = {
                "kind": "method",
                "label": f"{method.owner}.{method.name}",
                "data": {
                    "domain": method.domain,
                    "domainTitle": method.domain_title,
                    "owner": method.owner,
                    "role": method.role,
                    "signature": method.signature,
                },
                "evidence": [{"kind": "file", "source": method.rel_path}],
            }

        for fn in pf.functions:
            fn_id = f"function:{fn.name}"
            entities[fn_id] = {
                "kind": "function",
                "label": fn.name,
                "data": {
                    "domain": fn.domain,
                    "domainTitle": fn.domain_title,
                    "signature": fn.signature,
                },
                "evidence": [{"kind": "file", "source": fn.rel_path}],
            }

        for rec_name, fields in pf.records:
            entities[f"record:{rec_name}"] = {
                "kind": "record",
                "label": rec_name,
                "data": {
                    "domain": pf.domain,
                    "domainTitle": pf.domain_title,
                    "fields": fields,
                },
                "evidence": [{"kind": "file", "source": pf.rel_path}],
            }

        for enum_name, variants in pf.enums:
            entities[f"enum:{enum_name}"] = {
                "kind": "enum",
                "label": enum_name,
                "data": {
                    "domain": pf.domain,
                    "domainTitle": pf.domain_title,
                    "variants": variants,
                },
                "evidence": [{"kind": "file", "source": pf.rel_path}],
            }

        for err_name, is_flat, variants in pf.errors:
            entities[f"error:{err_name}"] = {
                "kind": "error",
                "label": err_name,
                "data": {
                    "domain": pf.domain,
                    "domainTitle": pf.domain_title,
                    "flat": is_flat,
                    "variants": variants,
                },
                "evidence": [{"kind": "file", "source": pf.rel_path}],
            }

    # Connect `exposes` relationships for methods whose owner object exists
    for pf in parsed_files:
        for method in pf.methods:
            owner_id = f"object:{method.owner}"
            method_id = f"method:{method.owner}.{method.name}"
            if owner_id in entities and method_id in entities:
                rel_id = f"exposes:{method.owner}->{method.owner}.{method.name}"
                relationships[rel_id] = {
                    "kind": "exposes",
                    "from": owner_id,
                    "to": method_id,
                    "evidence": [{"kind": "file", "source": method.rel_path}],
                }

    # Collect `canopy::<mod>` core modules and connect `bridges` relationships
    for pf in parsed_files:
        non_fn_code = "\n".join(pf.non_fn_code_chunks)
        non_fn_mods = set(pf.imported_mods) | extract_canopy_mods_from_code(
            non_fn_code, pf.mod_aliases
        )

        # Free functions bridge the core modules referenced in their bodies
        fn_all_mods: set[str] = set()
        for fn in pf.functions:
            fn_mods = extract_canopy_mods_from_code(fn.body_masked, pf.mod_aliases)
            fn_all_mods.update(fn_mods)
            for mod in sorted(fn_mods):
                core_module_files.setdefault(mod, set()).add(pf.rel_path)
                rel_id = f"bridges:{fn.name}->canopy::{mod}"
                relationships[rel_id] = {
                    "kind": "bridges",
                    "from": f"function:{fn.name}",
                    "to": f"core-module:canopy::{mod}",
                    "evidence": [{"kind": "file", "source": pf.rel_path}],
                }
                core_module_bridged.add(mod)

        # Objects defined or extended in this file bridge the file's non-fn core modules
        owners = [o for o in sorted(set(pf.objects) | pf.impl_owners) if f"object:{o}" in entities]
        for mod in sorted(non_fn_mods):
            core_module_files.setdefault(mod, set()).add(pf.rel_path)
            for owner in owners:
                rel_id = f"bridges:{owner}->canopy::{mod}"
                if rel_id not in relationships:
                    relationships[rel_id] = {
                        "kind": "bridges",
                        "from": f"object:{owner}",
                        "to": f"core-module:canopy::{mod}",
                        "evidence": [{"kind": "file", "source": pf.rel_path}],
                    }
                    core_module_bridged.add(mod)

        # Ensure any core-module imported in a file without objects/functions still gets bridged
        for mod in sorted((non_fn_mods | fn_all_mods) - core_module_bridged):
            core_module_files.setdefault(mod, set()).add(pf.rel_path)

    # Emit core-module entities and guarantee at least one incoming bridge per core-module
    fallback_sources = [eid for eid, ent in sorted(entities.items()) if ent["kind"] == "object"]
    if not fallback_sources:
        fallback_sources = [eid for eid, ent in sorted(entities.items()) if ent["kind"] == "function"]
    if not fallback_sources:
        fallback_sources = sorted(entities.keys())

    for mod, files in sorted(core_module_files.items()):
        mod_id = f"core-module:canopy::{mod}"
        entities[mod_id] = {
            "kind": "core-module",
            "label": f"canopy::{mod}",
            "data": {
                "domain": "core",
                "domainTitle": "Bridged Canopy Core",
            },
            "evidence": [{"kind": "file", "source": path} for path in sorted(files)],
        }
        if mod not in core_module_bridged and fallback_sources:
            src_id = fallback_sources[0]
            src_name = src_id.split(":", 1)[1]
            rel_id = f"bridges:{src_name}->canopy::{mod}"
            relationships[rel_id] = {
                "kind": "bridges",
                "from": src_id,
                "to": mod_id,
                "evidence": [{"kind": "file", "source": path} for path in sorted(files)],
            }

    result(entities=entities, relationships=relationships)


if __name__ == "__main__":
    main()
