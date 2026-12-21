#!/usr/bin/env python3
"""Structural style checks that Clippy cannot enforce.

Checks Rust source trees (`src/` directories) for:
- Banned standalone grab-bag file and directory names (utils, common, misc, etc.)
- Ticket or issue numbered filenames (fix_1423.rs, jira_88.rs, issue-42.rs)

Optionally reports how many Cargo crates a git diff touched (`--diff-base <ref>`).
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

BANNED_NAMES = frozenset(
    {
        "utils",
        "common",
        "misc",
        "helpers",
        "shared",
        "data",
        "info",
        "obj",
        "item",
        "val",
        "temp",
        "foo",
    }
)

TICKET_PATTERNS = (
    re.compile(r"^(?:fix|bug|issue|ticket|jira|pr|gh|task)[_-]?\d+$", re.IGNORECASE),
    re.compile(r"^[a-z]{2,10}-\d+$", re.IGNORECASE),
)

SKIP_DIRS = frozenset({".git", "target", "node_modules"})


def is_banned_stem(stem: str) -> str | None:
    lower = stem.lower()
    if lower in BANNED_NAMES:
        return f"banned grab-bag name `{stem}`"
    for pat in TICKET_PATTERNS:
        if pat.match(lower):
            return f"ticket-numbered name `{stem}`"
    return None


def check_source_tree(root: Path) -> list[str]:
    violations: list[str] = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
        current = Path(dirpath)
        parts = current.parts
        if "src" not in parts:
            continue

        # Check directory names below `src/`
        src_idx = len(parts) - 1 - parts[::-1].index("src")
        rel_dirs = parts[src_idx + 1 :]
        if rel_dirs:
            reason = is_banned_stem(rel_dirs[-1])
            if reason:
                violations.append(f"{current}: {reason}")

        for filename in sorted(filenames):
            if not filename.endswith(".rs"):
                continue
            stem = Path(filename).stem
            reason = is_banned_stem(stem)
            if reason:
                violations.append(f"{current / filename}: {reason}")

    return violations


def find_enclosing_crate(path: Path, repo_root: Path) -> Path | None:
    cur = path if path.is_dir() else path.parent
    while True:
        if (cur / "Cargo.toml").is_file():
            return cur
        if cur == repo_root or cur == cur.parent:
            return None
        cur = cur.parent


def report_touched_crates(diff_base: str) -> int:
    repo_root = Path(
        subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip()
    )
    out = subprocess.check_output(
        ["git", "diff", "--name-only", f"{diff_base}...HEAD"], text=True
    )
    crates: set[str] = set()
    for line in out.splitlines():
        if not line.strip():
            continue
        crate_dir = find_enclosing_crate(repo_root / line, repo_root)
        if crate_dir is not None:
            crates.add(str(crate_dir.relative_to(repo_root)))
    print(f"Touched crates relative to {diff_base}: {len(crates)}")
    for crate in sorted(crates):
        print(f"  - {crate}")
    return len(crates)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "paths",
        nargs="*",
        default=["."],
        help="Directories to scan for Rust src/ trees (default: current directory)",
    )
    parser.add_argument(
        "--diff-base",
        help="Optional git ref to report how many crates this branch modified",
    )
    args = parser.parse_args()

    violations: list[str] = []
    for raw in args.paths:
        p = Path(raw)
        if not p.exists():
            print(f"error: path does not exist: {p}", file=sys.stderr)
            return 2
        violations.extend(check_source_tree(p))

    if args.diff_base:
        report_touched_crates(args.diff_base)

    if violations:
        print("Structural style violations found:", file=sys.stderr)
        for v in sorted(set(violations)):
            print(f"  - {v}", file=sys.stderr)
        return 1

    print("Structural check passed: zero banned grab-bag or ticket-numbered module names.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
