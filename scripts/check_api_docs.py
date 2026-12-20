#!/usr/bin/env python3
"""Fail when a registered API route has no entry in docs/API.md.

The route table in crates/lumenqraph-api/src/routes/mod.rs is the source of
truth. Every method/path pair registered there must have a
``### `METHOD /path` `` heading in docs/API.md. Path parameter names are
normalised (``:contract_id`` and ``:id`` are the same shape), and duplicate
registrations of the same path/method (for example the two /metrics branches)
count once.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
ROUTER = ROOT / "crates" / "lumenqraph-api" / "src" / "routes" / "mod.rs"
DOC = ROOT / "docs" / "API.md"

METHODS = ("get", "post", "delete", "patch", "put")
METHOD_RE = re.compile(r"(?<![A-Za-z0-9_])(" + "|".join(METHODS) + r")\(")
PARAM_RE = re.compile(r"(?::[A-Za-z0-9_]+|\{[A-Za-z0-9_]+\})")
HEADING_RE = re.compile(r"^### `(GET|POST|DELETE|PATCH|PUT) ([^`]+)`\s*$")


def normalise_path(path: str) -> str:
    path = path.strip().rstrip("/") or "/"
    return PARAM_RE.sub(":param", path)


def extract_route_args(src: str):
    """Yield the argument text inside every ``.route(...)`` call."""
    marker = ".route("
    index = 0
    while True:
        start = src.find(marker, index)
        if start == -1:
            return
        pos = start + len(marker)
        depth = 1
        in_string = False
        escaped = False
        while pos < len(src) and depth:
            ch = src[pos]
            if in_string:
                if escaped:
                    escaped = False
                elif ch == "\\":
                    escaped = True
                elif ch == '"':
                    in_string = False
            elif ch == '"':
                in_string = True
            elif ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
            pos += 1
        yield src[start + len(marker) : pos - 1]
        index = pos


def registered_routes(src: str) -> set[tuple[str, str]]:
    routes: set[tuple[str, str]] = set()
    for args in extract_route_args(src):
        path_match = re.match(r'\s*"([^"]+)"', args)
        if not path_match:
            continue
        path = normalise_path(path_match.group(1))
        rest = args[path_match.end() :]
        for method in METHOD_RE.findall(rest):
            routes.add((method.upper(), path))
    return routes


def documented_routes(markdown: str) -> set[tuple[str, str]]:
    routes: set[tuple[str, str]] = set()
    for line in markdown.splitlines():
        match = HEADING_RE.match(line.strip())
        if match:
            routes.add((match.group(1), normalise_path(match.group(2))))
    return routes


def main() -> int:
    registered = registered_routes(ROUTER.read_text(encoding="utf-8"))
    documented = documented_routes(DOC.read_text(encoding="utf-8"))
    missing = sorted(registered - documented)

    if missing:
        print(
            "These registered API routes have no `### `METHOD /path`` heading in docs/API.md:",
            file=sys.stderr,
        )
        for method, path in missing:
            print(f"  {method} {path}", file=sys.stderr)
        return 1

    print(f"All {len(registered)} registered API routes are documented in docs/API.md.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
