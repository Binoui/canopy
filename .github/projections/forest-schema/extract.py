"""Extractor for the "forest-schema" projection.

Replays Canopy's SQLite migrations from `src/browser.rs` (and its sibling
migration modules) plus `server/src/schema.sql` into in-memory SQLite
databases, then introspects the resulting schemas into `database/v0`.
"""

from __future__ import annotations

from dataclasses import dataclass
import os
import re
import sqlite3
import sys

from projections import request, result

FOREST_ANCHOR = "src/browser.rs"
SYNC_SERVER_SCHEMA = "server/src/schema.sql"
FTS5_SHADOW_SUFFIXES = ("_data", "_idx", "_content", "_docsize", "_config")


@dataclass(frozen=True)
class Token:
    kind: str  # "ident" | "str" | "punct"
    value: str


@dataclass(frozen=True)
class SqlBatch:
    sql: str
    source_file: str


@dataclass(frozen=True)
class RebuildTable:
    table: str
    columns_sql: str
    source_file: str


MigrationAction = SqlBatch | RebuildTable


def _decode_rust_string(raw: str) -> str:
    out: list[str] = []
    i = 0
    n = len(raw)
    while i < n:
        ch = raw[i]
        if ch != "\\":
            out.append(ch)
            i += 1
            continue
        i += 1
        if i >= n:
            break
        esc = raw[i]
        if esc == "\n":
            i += 1
            while i < n and raw[i] in " \t\r\n":
                i += 1
        elif esc == "\r" and i + 1 < n and raw[i + 1] == "\n":
            i += 2
            while i < n and raw[i] in " \t\r\n":
                i += 1
        elif esc == "n":
            out.append("\n")
            i += 1
        elif esc == "r":
            out.append("\r")
            i += 1
        elif esc == "t":
            out.append("\t")
            i += 1
        elif esc == "0":
            out.append("\0")
            i += 1
        elif esc in ("\\", '"', "'"):
            out.append(esc)
            i += 1
        elif esc == "x" and i + 2 < n:
            out.append(chr(int(raw[i + 1 : i + 3], 16)))
            i += 3
        elif esc == "u" and i + 1 < n and raw[i + 1] == "{":
            end = raw.find("}", i + 2)
            if end != -1:
                out.append(chr(int(raw[i + 2 : end].replace("_", ""), 16)))
                i = end + 1
            else:
                i += 1
        else:
            out.append(esc)
            i += 1
    return "".join(out)


def tokenize_rust(source: str) -> list[Token]:
    tokens: list[Token] = []
    i = 0
    n = len(source)
    while i < n:
        ch = source[i]
        if ch in " \t\r\n":
            i += 1
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            nl = source.find("\n", i + 2)
            i = n if nl == -1 else nl + 1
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
                    i += 1
            continue

        if ch == "r" or (ch == "b" and i + 1 < n and source[i + 1] == "r"):
            start = i + (2 if ch == "b" else 1)
            j = start
            while j < n and source[j] == "#":
                j += 1
            if j < n and source[j] == '"':
                hashes = j - start
                closing = '"' + ("#" * hashes)
                end = source.find(closing, j + 1)
                if end == -1:
                    raise ValueError("Unterminated Rust raw string literal")
                tokens.append(Token("str", source[j + 1 : end]))
                i = end + len(closing)
                continue

        if ch == "b" and i + 1 < n and source[i + 1] == '"':
            i += 1
            ch = '"'

        if ch == '"':
            j = i + 1
            while j < n:
                if source[j] == "\\":
                    j += 2
                elif source[j] == '"':
                    break
                else:
                    j += 1
            if j >= n:
                raise ValueError("Unterminated Rust string literal")
            tokens.append(Token("str", _decode_rust_string(source[i + 1 : j])))
            i = j + 1
            continue

        if ch == "b" and i + 1 < n and source[i + 1] == "'":
            j = i + 2
            if j < n and source[j] == "\\":
                j += 2
            while j < n and source[j] != "'":
                j += 1
            i = j + 1
            continue

        # Rust lifetimes ('a, '_) share the leading quote with char literals.
        if ch == "'":
            if i + 1 < n and source[i + 1] == "\\":
                j = i + 2
                while j < n and source[j] != "'" and source[j] != "\n":
                    j += 1
                if j < n and source[j] == "'":
                    i = j + 1
                    continue
            elif i + 2 < n and source[i + 1] not in ("'", "\n") and source[i + 2] == "'":
                i += 3
                continue
            tokens.append(Token("punct", "'"))
            i += 1
            continue

        if ch.isalpha() or ch == "_":
            j = i + 1
            while j < n and (source[j].isalnum() or source[j] == "_"):
                j += 1
            tokens.append(Token("ident", source[i:j]))
            i = j
            continue

        if ch.isdigit():
            j = i + 1
            while j < n and (source[j].isalnum() or source[j] == "_"):
                j += 1
            tokens.append(Token("ident", source[i:j]))
            i = j
            continue

        if ch == ":" and i + 1 < n and source[i + 1] == ":":
            tokens.append(Token("punct", "::"))
            i += 2
            continue

        tokens.append(Token("punct", ch))
        i += 1
    return tokens


def _match_delim(tokens: list[Token], start: int, open_p: str, close_p: str) -> int:
    depth = 0
    for i in range(start, len(tokens)):
        tok = tokens[i]
        if tok.kind == "punct" and tok.value == open_p:
            depth += 1
        elif tok.kind == "punct" and tok.value == close_p:
            depth -= 1
            if depth == 0:
                return i
    return len(tokens) - 1


def _strip_cfg_test(tokens: list[Token]) -> list[Token]:
    out: list[Token] = []
    i = 0
    n = len(tokens)
    while i < n:
        if (
            tokens[i] == Token("punct", "#")
            and i + 1 < n
            and tokens[i + 1] == Token("punct", "[")
        ):
            attr_end = _match_delim(tokens, i + 1, "[", "]")
            attr_idents = [t.value for t in tokens[i + 2 : attr_end] if t.kind == "ident"]
            if attr_idents and attr_idents[0] == "cfg" and "test" in attr_idents[1:]:
                j = attr_end + 1
                while j < n:
                    if tokens[j] == Token("punct", "{"):
                        j = _match_delim(tokens, j, "{", "}") + 1
                        break
                    if tokens[j] == Token("punct", ";"):
                        j += 1
                        break
                    j += 1
                i = j
                continue
        out.append(tokens[i])
        i += 1
    return out


@dataclass
class RustModule:
    name: str
    source_file: str
    consts: dict[str, str]
    functions: dict[str, list[Token]]


def parse_rust_module(name: str, source_file: str, source: str) -> RustModule:
    tokens = _strip_cfg_test(tokenize_rust(source))
    consts: dict[str, str] = {}
    functions: dict[str, list[Token]] = {}
    i = 0
    n = len(tokens)
    while i < n:
        tok = tokens[i]
        if tok == Token("ident", "const") and i + 1 < n and tokens[i + 1].kind == "ident":
            const_name = tokens[i + 1].value
            j = i + 2
            while j < n and tokens[j] not in (Token("punct", "="), Token("punct", ";")):
                j += 1
            if j + 1 < n and tokens[j] == Token("punct", "=") and tokens[j + 1].kind == "str":
                consts.setdefault(const_name, tokens[j + 1].value)
            i = j + 1
            continue
        if tok == Token("ident", "fn") and i + 1 < n and tokens[i + 1].kind == "ident":
            fn_name = tokens[i + 1].value
            j = i + 2
            while j < n and tokens[j] not in (Token("punct", "{"), Token("punct", ";")):
                j += 1
            if j < n and tokens[j] == Token("punct", "{"):
                end = _match_delim(tokens, j, "{", "}")
                functions.setdefault(fn_name, tokens[j + 1 : end])
                i = end + 1
                continue
        i += 1
    return RustModule(name=name, source_file=source_file, consts=consts, functions=functions)


class RustModuleSet:
    def __init__(self, root: str, files: set[str]) -> None:
        self._root = root
        self._files = files
        self._cache: dict[str, RustModule | None] = {}

    def _module_file(self, module_path: str) -> str | None:
        if module_path == "browser":
            return FOREST_ANCHOR if FOREST_ANCHOR in self._files else None
        parts = module_path.split("::")
        if not parts or parts[0] != "browser":
            return None
        rel = "/".join(parts[1:])
        candidates = (f"src/browser/{rel}.rs", f"src/browser/{rel}/mod.rs")
        for candidate in candidates:
            if candidate in self._files:
                return candidate
        return None

    def get(self, module_path: str) -> RustModule | None:
        if module_path in self._cache:
            return self._cache[module_path]
        rel = self._module_file(module_path)
        if rel is None:
            self._cache[module_path] = None
            return None
        with open(os.path.join(self._root, rel), encoding="utf-8") as fh:
            mod = parse_rust_module(module_path, rel, fh.read())
        self._cache[module_path] = mod
        return mod

    def resolve_path(self, current_module: str, segments: list[str]) -> tuple[RustModule | None, str]:
        if len(segments) == 1:
            return self.get(current_module), segments[0]
        cur = current_module.split("::")
        idx = 0
        if segments[0] == "crate":
            cur = []
            idx = 1
        elif segments[0] == "self":
            idx = 1
        else:
            while idx < len(segments) - 1 and segments[idx] == "super":
                if cur:
                    cur.pop()
                idx += 1
        target_parts = cur + segments[idx:-1]
        return self.get("::".join(target_parts)), segments[-1]


def _split_call_args(tokens: list[Token]) -> list[list[Token]]:
    args: list[list[Token]] = []
    cur: list[Token] = []
    depth = 0
    for tok in tokens:
        if tok.kind == "punct" and tok.value in ("(", "[", "{"):
            depth += 1
        elif tok.kind == "punct" and tok.value in (")", "]", "}"):
            depth -= 1
        elif depth == 0 and tok == Token("punct", ","):
            args.append(cur)
            cur = []
            continue
        cur.append(tok)
    if cur:
        args.append(cur)
    return args


def _parse_path(tokens: list[Token]) -> list[str] | None:
    if not tokens:
        return None
    segments: list[str] = []
    expect_ident = True
    for tok in tokens:
        if expect_ident:
            if tok.kind != "ident":
                return None
            segments.append(tok.value)
            expect_ident = False
        else:
            if tok != Token("punct", "::"):
                return None
            expect_ident = True
    return segments if not expect_ident else None


def collect_migration_actions(
    modules: RustModuleSet,
    module_path: str,
    fn_name: str,
    visited: set[tuple[str, str]] | None = None,
) -> list[MigrationAction]:
    if visited is None:
        visited = set()
    key = (module_path, fn_name)
    if key in visited:
        return []
    visited.add(key)

    mod = modules.get(module_path)
    if mod is None or fn_name not in mod.functions:
        return []
    body = mod.functions[fn_name]
    actions: list[MigrationAction] = []
    i = 0
    n = len(body)
    while i < n:
        if (
            body[i] == Token("punct", ".")
            and i + 2 < n
            and body[i + 1] == Token("ident", "execute_batch")
            and body[i + 2] == Token("punct", "(")
        ):
            end = _match_delim(body, i + 2, "(", ")")
            arg_tokens = body[i + 3 : end]
            while arg_tokens and arg_tokens[-1] == Token("punct", ","):
                arg_tokens = arg_tokens[:-1]
            if len(arg_tokens) == 1 and arg_tokens[0].kind == "str":
                actions.append(SqlBatch(arg_tokens[0].value, mod.source_file))
            else:
                path = _parse_path(arg_tokens)
                if path:
                    target_mod, const_name = modules.resolve_path(module_path, path)
                    if target_mod and const_name in target_mod.consts:
                        actions.append(
                            SqlBatch(target_mod.consts[const_name], target_mod.source_file)
                        )
            i = end + 1
            continue

        if body[i].kind == "ident" and (i == 0 or body[i - 1] != Token("punct", ".")):
            j = i
            segments = [body[j].value]
            while (
                j + 2 < n
                and body[j + 1] == Token("punct", "::")
                and body[j + 2].kind == "ident"
            ):
                j += 2
                segments.append(body[j].value)
            if j + 1 < n and body[j + 1] == Token("punct", "("):
                end = _match_delim(body, j + 1, "(", ")")
                call_args = _split_call_args(body[j + 2 : end])
                if segments[-1] == "never_reuse_ids" and len(call_args) == 3:
                    if (
                        len(call_args[1]) == 1
                        and call_args[1][0].kind == "str"
                        and len(call_args[2]) == 1
                        and call_args[2][0].kind == "str"
                    ):
                        actions.append(
                            RebuildTable(
                                table=call_args[1][0].value,
                                columns_sql=call_args[2][0].value,
                                source_file=mod.source_file,
                            )
                        )
                else:
                    target_mod, target_fn = modules.resolve_path(module_path, segments)
                    if target_mod is not None and target_fn in target_mod.functions:
                        actions.extend(
                            collect_migration_actions(
                                modules, target_mod.name, target_fn, visited
                            )
                        )
                i = end + 1
                continue
        i += 1
    return actions


def _record_sources(
    conn: sqlite3.Connection,
    source_file: str,
    prev_sql: dict[tuple[str, str], str],
    sources: dict[tuple[str, str], list[str]],
) -> None:
    rows = conn.execute(
        "SELECT type, name, sql FROM sqlite_master WHERE type IN ('table', 'index') AND sql IS NOT NULL"
    ).fetchall()
    current = {(obj_type, name): sql for obj_type, name, sql in rows}
    for key, sql in current.items():
        if prev_sql.get(key) != sql:
            file_list = sources.setdefault(key, [])
            if source_file not in file_list:
                file_list.append(source_file)
    for key in list(prev_sql):
        if key not in current:
            prev_sql.pop(key, None)
    prev_sql.update(current)


def replay_forest(root: str, files: set[str]) -> tuple[sqlite3.Connection, dict[tuple[str, str], list[str]]]:
    modules = RustModuleSet(root, files)
    actions = collect_migration_actions(modules, "browser", "with_connection")
    if not actions:
        raise RuntimeError("No SQLite migrations found in src/browser.rs::with_connection")

    conn = sqlite3.connect(":memory:")
    prev_sql: dict[tuple[str, str], str] = {}
    sources: dict[tuple[str, str], list[str]] = {}

    for action in actions:
        if isinstance(action, SqlBatch):
            conn.executescript(action.sql)
            _record_sources(conn, action.source_file, prev_sql, sources)
        elif isinstance(action, RebuildTable):
            dependents = [
                row[0]
                for row in conn.execute(
                    "SELECT sql FROM sqlite_master WHERE tbl_name = ? AND type IN ('index', 'trigger') AND sql IS NOT NULL",
                    (action.table,),
                ).fetchall()
            ]
            conn.executescript(
                f'CREATE TABLE "{action.table}_next" ({action.columns_sql});'
                f'DROP TABLE "{action.table}";'
                f'ALTER TABLE "{action.table}_next" RENAME TO "{action.table}";'
            )
            for dep_sql in dependents:
                conn.executescript(dep_sql)
            _record_sources(conn, action.source_file, prev_sql, sources)
    return conn, sources


def replay_sql_file(root: str, rel_path: str) -> tuple[sqlite3.Connection, dict[tuple[str, str], list[str]]]:
    with open(os.path.join(root, rel_path), encoding="utf-8") as fh:
        sql = fh.read()
    conn = sqlite3.connect(":memory:")
    prev_sql: dict[tuple[str, str], str] = {}
    sources: dict[tuple[str, str], list[str]] = {}
    conn.executescript(sql)
    _record_sources(conn, rel_path, prev_sql, sources)
    return conn, sources


def _logical_type(raw_type: str) -> tuple[str, str | None]:
    cleaned = raw_type.strip()
    if not cleaned:
        return "text", None
    upper = cleaned.upper()
    if "INT" in upper:
        return "integer", cleaned
    if any(tok in upper for tok in ("CHAR", "CLOB", "TEXT")):
        return "text", cleaned
    if "BLOB" in upper:
        return "blob", cleaned
    if any(tok in upper for tok in ("REAL", "FLOA", "DOUB")):
        return "real", cleaned
    return "numeric", cleaned


def _split_top_level_commas(text: str) -> list[str]:
    parts: list[str] = []
    cur: list[str] = []
    depth = 0
    in_quote: str | None = None
    i = 0
    while i < len(text):
        ch = text[i]
        if in_quote is not None:
            cur.append(ch)
            if ch == in_quote:
                if i + 1 < len(text) and text[i + 1] == in_quote:
                    cur.append(text[i + 1])
                    i += 2
                    continue
                in_quote = None
            i += 1
            continue
        if ch in ("'", '"'):
            in_quote = ch
            cur.append(ch)
        elif ch == "(":
            depth += 1
            cur.append(ch)
        elif ch == ")":
            depth -= 1
            cur.append(ch)
        elif ch == "," and depth == 0:
            parts.append("".join(cur).strip())
            cur = []
        else:
            cur.append(ch)
        i += 1
    tail = "".join(cur).strip()
    if tail:
        parts.append(tail)
    return parts


def _parse_index_sql(sql: str) -> tuple[list[str], str | None]:
    match = re.search(r"\bON\s+(?:\"[^\"]+\"|\w+)\s*\(", sql, flags=re.IGNORECASE)
    if not match:
        return [], None
    open_paren = match.end() - 1
    depth = 0
    in_quote: str | None = None
    close_paren = -1
    for idx in range(open_paren, len(sql)):
        ch = sql[idx]
        if in_quote is not None:
            if ch == in_quote:
                in_quote = None
            continue
        if ch in ("'", '"'):
            in_quote = ch
        elif ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                close_paren = idx
                break
    if close_paren == -1:
        return [], None
    exprs = _split_top_level_commas(sql[open_paren + 1 : close_paren])
    rest = sql[close_paren + 1 :].strip()
    where_match = re.match(r"WHERE\s+(.+)$", rest, flags=re.IGNORECASE | re.DOTALL)
    where_clause = re.sub(r"\s+", " ", where_match.group(1)).strip() if where_match else None
    return exprs, where_clause


def _is_autoincrement_column(table_sql: str, col_name: str) -> bool:
    pattern = rf"\b{re.escape(col_name)}\b\s+INTEGER\s+PRIMARY\s+KEY\s+AUTOINCREMENT\b"
    return bool(re.search(pattern, table_sql, flags=re.IGNORECASE))


def _evidence_for(paths: list[str]) -> list[dict[str, str]]:
    return [{"kind": "file", "source": p} for p in sorted(set(paths))]


def introspect_database(
    conn: sqlite3.Connection,
    db_name: str,
    sources: dict[tuple[str, str], list[str]],
    default_source: str,
    entities: dict[str, dict],
    relationships: list[dict],
) -> None:
    master_tables = conn.execute(
        "SELECT name, sql FROM sqlite_master WHERE type = 'table' ORDER BY name"
    ).fetchall()

    virtual_tables: dict[str, str] = {}
    for name, sql in master_tables:
        if sql:
            vm = re.match(
                r"^\s*CREATE\s+VIRTUAL\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:\"[^\"]+\"|\w+)\s+USING\s+(\w+)",
                sql,
                flags=re.IGNORECASE,
            )
            if vm:
                virtual_tables[name] = vm.group(1).lower()

    shadow_tables = {
        f"{vname}{suffix}"
        for vname, module in virtual_tables.items()
        if module == "fts5"
        for suffix in FTS5_SHADOW_SUFFIXES
    }

    live_tables: list[tuple[str, str]] = []
    for name, sql in master_tables:
        if name.startswith("sqlite_") or name in shadow_tables:
            continue
        live_tables.append((name, sql or ""))

    table_pk_cols: dict[str, list[str]] = {}
    live_table_names = {name for name, _ in live_tables}

    for table_name, table_sql in live_tables:
        table_id = f"table:{db_name}.{table_name}"
        table_label = f"sync.{table_name}" if db_name == "sync-server" else table_name
        table_files = sources.get(("table", table_name)) or [default_source]
        table_data: dict[str, object] = {"schema": db_name}
        if table_name in virtual_tables:
            table_data["virtual"] = virtual_tables[table_name]
        if re.search(r"\bWITHOUT\s+ROWID\s*$", table_sql, flags=re.IGNORECASE):
            table_data["withoutRowid"] = True

        entities[table_id] = {
            "kind": "table",
            "label": table_label,
            "data": table_data,
            "evidence": _evidence_for(table_files),
        }

        col_rows = conn.execute(f'PRAGMA table_info("{table_name}")').fetchall()
        pk_pairs: list[tuple[int, str]] = []
        for _cid, col_name, col_type, notnull, dflt_value, pk in col_rows:
            is_pk = bool(pk > 0)
            if is_pk:
                pk_pairs.append((pk, col_name))
            logical, db_type = _logical_type(col_type or "")
            col_data: dict[str, object] = {
                "type": logical,
                "databaseType": db_type,
                "nullable": not bool(notnull) and not is_pk,
                "primaryKey": is_pk,
            }
            if dflt_value is not None:
                col_data["default"] = str(dflt_value)
            if is_pk and _is_autoincrement_column(table_sql, col_name):
                col_data["autoIncrement"] = True

            col_id = f"column:{db_name}.{table_name}.{col_name}"
            entities[col_id] = {
                "kind": "column",
                "label": col_name,
                "data": col_data,
                "evidence": _evidence_for(table_files),
            }
            relationships.append(
                {
                    "id": f"contains:{table_id}->{col_id}",
                    "kind": "contains",
                    "from": table_id,
                    "to": col_id,
                }
            )
        table_pk_cols[table_name] = [col for _, col in sorted(pk_pairs)]

        if table_name in virtual_tables:
            continue

        index_sql_map = {
            name: sql
            for name, sql in conn.execute(
                "SELECT name, sql FROM sqlite_master WHERE type = 'index' AND tbl_name = ?",
                (table_name,),
            ).fetchall()
        }
        for _seq, idx_name, is_unique, origin, is_partial in conn.execute(
            f'PRAGMA index_list("{table_name}")'
        ).fetchall():
            if origin == "pk":
                continue
            info_rows = conn.execute(f'PRAGMA index_info("{idx_name}")').fetchall()
            cols = [row[2] for row in info_rows]
            idx_sql = index_sql_map.get(idx_name)
            parsed_exprs, where_clause = _parse_index_sql(idx_sql) if idx_sql else ([], None)
            if any(c is None for c in cols) or not cols:
                cols = [
                    expr if cols[i] is None else cols[i]
                    for i, expr in enumerate(parsed_exprs)
                    if i < len(cols)
                ] if len(parsed_exprs) == len(cols) and cols else parsed_exprs
            cols = [c for c in cols if c is not None]

            if origin == "u":
                constraint_id = f"constraint:{db_name}.{table_name}.unique:{','.join(cols)}"
                constraint_label = f"unique({', '.join(cols)})"
                constraint_files = table_files
            else:
                constraint_id = f"constraint:{db_name}.{table_name}.{idx_name}"
                constraint_label = idx_name
                constraint_files = sources.get(("index", idx_name)) or table_files

            constraint_data: dict[str, object] = {
                "type": "unique" if is_unique else "index",
                "table": table_name,
                "columns": cols,
            }
            if is_partial and where_clause:
                constraint_data["where"] = where_clause

            entities[constraint_id] = {
                "kind": "constraint",
                "label": constraint_label,
                "data": constraint_data,
                "evidence": _evidence_for(constraint_files),
            }
            relationships.append(
                {
                    "id": f"contains:{table_id}->{constraint_id}",
                    "kind": "contains",
                    "from": table_id,
                    "to": constraint_id,
                }
            )

    for table_name, _ in live_tables:
        if table_name in virtual_tables:
            continue
        fk_groups: dict[int, list[tuple]] = {}
        for row in conn.execute(f'PRAGMA foreign_key_list("{table_name}")').fetchall():
            fk_groups.setdefault(row[0], []).append(row)

        table_files = sources.get(("table", table_name)) or [default_source]
        for fk_id in sorted(fk_groups):
            rows = sorted(fk_groups[fk_id], key=lambda r: r[1])
            ref_table = rows[0][2]
            if ref_table not in live_table_names:
                continue
            from_cols = [r[3] for r in rows]
            to_cols = [r[4] for r in rows]
            if any(c is None for c in to_cols):
                to_cols = table_pk_cols.get(ref_table, [])
            on_update = rows[0][5]
            on_delete = rows[0][6]
            fk_data: dict[str, object] = {
                "columns": from_cols,
                "principalColumns": to_cols,
            }
            if on_delete and on_delete.upper() != "NO ACTION":
                fk_data["onDelete"] = on_delete
            if on_update and on_update.upper() != "NO ACTION":
                fk_data["onUpdate"] = on_update

            relationships.append(
                {
                    "id": f"fk:{db_name}.{table_name}->{ref_table}:{','.join(from_cols)}",
                    "kind": "foreign-key",
                    "from": f"table:{db_name}.{table_name}",
                    "to": f"table:{db_name}.{ref_table}",
                    "data": fk_data,
                    "evidence": _evidence_for(table_files),
                }
            )


def main() -> None:
    files = set(request.files())
    has_forest = request.subject_exists(FOREST_ANCHOR)
    has_server = SYNC_SERVER_SCHEMA in files
    if not has_forest and not request.subject_exists(SYNC_SERVER_SCHEMA):
        result(schema="database/v0")
        return

    entities: dict[str, dict] = {}
    relationships: list[dict] = []

    if has_forest:
        forest_conn, forest_sources = replay_forest(request.root, files)
        try:
            introspect_database(
                forest_conn,
                "forest",
                forest_sources,
                FOREST_ANCHOR,
                entities,
                relationships,
            )
        finally:
            forest_conn.close()

    if has_server:
        server_conn, server_sources = replay_sql_file(request.root, SYNC_SERVER_SCHEMA)
        try:
            introspect_database(
                server_conn,
                "sync-server",
                server_sources,
                SYNC_SERVER_SCHEMA,
                entities,
                relationships,
            )
        finally:
            server_conn.close()

    result(entities=entities, relationships=relationships, schema="database/v0")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print(f"forest-schema extractor failed: {exc}", file=sys.stderr)
        sys.exit(1)
