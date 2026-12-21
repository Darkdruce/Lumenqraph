#!/usr/bin/env python3
"""Check that docs/KNOWN_GAPS.md stays auditable.

Every row in the gap table must name an open tracking issue, and the
"audited against" commit must still be reachable from the current HEAD.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOC = ROOT / "docs" / "KNOWN_GAPS.md"
REPO = "Lumen-Scribe/Lumenqraph"
ISSUE_LINK_RE = re.compile(
    r"\[#(\d+)\]\(https://github\.com/Lumen-Scribe/Lumenqraph/issues/\d+\)"
)
AUDITED_RE = re.compile(r"^_Audited against `main` at `([0-9a-f]{7,40})`\._\s*$")


def git(*args: str) -> str:
    return subprocess.check_output(
        ["git", *args], cwd=ROOT, text=True, stderr=subprocess.STDOUT
    ).strip()


def parse_rows(text: str) -> list[tuple[str, str, str]]:
    rows: list[tuple[str, str, str]] = []
    for line in text.splitlines():
        if not line.strip().startswith("|"):
            continue
        if re.match(r"^\|\s*-", line):
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if len(cells) != 3:
            continue
        if cells[0].lower().startswith("closed issue"):
            continue
        rows.append((cells[0], cells[1], cells[2]))
    return rows


def audited_sha(text: str) -> str | None:
    for line in text.splitlines():
        match = AUDITED_RE.match(line.strip())
        if match:
            return match.group(1)
    return None


def offline_checks(text: str) -> int:
    rows = parse_rows(text)
    if not rows:
        print("docs/KNOWN_GAPS.md has no gap-table rows.", file=sys.stderr)
        return 1

    failed = False
    for closed, what, tracking in rows:
        if not closed or not what:
            print("A KNOWN_GAPS row is missing its closed-issue or description column.", file=sys.stderr)
            failed = True
            continue
        issue_numbers = ISSUE_LINK_RE.findall(tracking)
        if not issue_numbers:
            print(
                f"Row {closed!r} has no open tracking-issue link in its third column.",
                file=sys.stderr,
            )
            failed = True

    sha = audited_sha(text)
    if sha is None:
        print("docs/KNOWN_GAPS.md is missing the '_Audited against `main` at `<sha>`._' line.", file=sys.stderr)
        return 1

    try:
        git("rev-parse", "--verify", f"{sha}^{{commit}}")
    except subprocess.CalledProcessError:
        print(f"Audited commit {sha} does not exist.", file=sys.stderr)
        return 1

    try:
        subprocess.run(
            ["git", "merge-base", "--is-ancestor", sha, "HEAD"],
            cwd=ROOT, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
    except subprocess.CalledProcessError:
        print(f"Audited commit {sha} is not an ancestor of HEAD.", file=sys.stderr)
        return 1

    if failed:
        return 1
    print(f"KNOWN_GAPS audit OK: {len(rows)} row(s), audited commit {sha}.")
    return 0


def update_audited_line() -> int:
    short = git("rev-parse", "--short=7", "HEAD")
    text = DOC.read_text(encoding="utf-8")
    new_line = f"_Audited against `main` at `{short}`._"
    lines = text.splitlines()
    replaced = False
    for i, line in enumerate(lines):
        if AUDITED_RE.match(line.strip()):
            lines[i] = new_line
            replaced = True
            break
    if not replaced:
        if lines and lines[-1].strip():
            lines.append("")
        lines.append(new_line)
    DOC.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"Updated audited commit to {short}.")
    return 0


def check_open_issues(text: str) -> int:
    issue_numbers: list[str] = []
    for _closed, _what, tracking in parse_rows(text):
        issue_numbers.extend(ISSUE_LINK_RE.findall(tracking))
    # Preserve order but drop duplicates.
    seen: set[str] = set()
    unique: list[str] = []
    for number in issue_numbers:
        if number not in seen:
            seen.add(number)
            unique.append(number)

    failed = False
    for number in unique:
        try:
            output = subprocess.check_output(
                ["gh", "issue", "view", number, "--repo", REPO, "--json", "state"],
                cwd=ROOT, text=True, stderr=subprocess.STDOUT,
            )
        except (subprocess.CalledProcessError, FileNotFoundError) as exc:
            print(f"Could not read issue #{number}: {exc}", file=sys.stderr)
            failed = True
            continue
        try:
            state = json.loads(output).get("state")
        except json.JSONDecodeError:
            print(f"Could not parse gh output for issue #{number}.", file=sys.stderr)
            failed = True
            continue
        if state != "OPEN":
            print(f"Tracking issue #{number} is {state}, not OPEN.", file=sys.stderr)
            failed = True
        else:
            print(f"Tracking issue #{number} is OPEN.")
    return 1 if failed else 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--update", action="store_true", help="rewrite the audited commit to HEAD")
    parser.add_argument("--check-open", action="store_true", help="verify tracking issues are open via gh")
    args = parser.parse_args()

    text = DOC.read_text(encoding="utf-8")
    if args.update:
        return update_audited_line()

    result = offline_checks(text)
    if result:
        return result
    if args.check_open:
        return check_open_issues(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
