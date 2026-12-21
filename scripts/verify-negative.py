#!/usr/bin/env python3
"""Negative test harness for rust-style-guide.

Proves that key `deny` lints in workspace-lints.toml, rustdoc checks, and
scripts/check-structure.py actually reject violating code.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent


def strip_lint_header(text: str) -> str:
    lines = text.splitlines()
    idx = 0
    while idx < len(lines) and (lines[idx].startswith("#") or lines[idx].strip() == ""):
        idx += 1
    return "\n".join(lines[idx:]).strip()


def run_negative_clippy_case(
    name: str,
    src: str,
    expected_substring: str,
    extra_manifest: str = "",
    run_doc: bool = False,
) -> None:
    lints_body = strip_lint_header((REPO_ROOT / "workspace-lints.toml").read_text())
    with tempfile.TemporaryDirectory(prefix=f"rsg-neg-{name}-") as tmp:
        root = Path(tmp)
        (root / "crates" / "neg" / "src").mkdir(parents=True)
        shutil.copy(REPO_ROOT / "clippy.toml", root / "clippy.toml")
        (root / "Cargo.toml").write_text(
            f"""[workspace]
resolver = "3"
members = ["crates/*"]

{lints_body}
"""
        )
        (root / "crates" / "neg" / "Cargo.toml").write_text(
            f"""[package]
name = "neg"
version = "0.1.0"
edition = "2024"

[lints]
workspace = true
{extra_manifest}
"""
        )
        (root / "crates" / "neg" / "src" / "lib.rs").write_text(src)

        env = os.environ.copy()
        env["CLIPPY_CONF_DIR"] = str(root)
        if run_doc:
            env["RUSTDOCFLAGS"] = "-D warnings"
            cmd = ["cargo", "doc", "--workspace", "--no-deps", "--document-private-items"]
        else:
            cmd = ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]

        proc = subprocess.run(cmd, cwd=root, env=env, capture_output=True, text=True)
        combined = proc.stdout + "\n" + proc.stderr
        if proc.returncode == 0:
            raise AssertionError(
                f"Negative case `{name}` unexpectedly passed!\nOutput:\n{combined}"
            )
        if expected_substring not in combined:
            raise AssertionError(
                f"Negative case `{name}` failed for the wrong reason.\n"
                f"Expected substring: {expected_substring!r}\nOutput:\n{combined}"
            )
        print(f"OK (rejected as expected): {name}")


def run_negative_structure_case() -> None:
    with tempfile.TemporaryDirectory(prefix="rsg-neg-struct-") as tmp:
        root = Path(tmp)
        src = root / "crates" / "demo" / "src"
        src.mkdir(parents=True)
        (src / "utils.rs").write_text("pub fn x() {}\n")
        (src / "fix_1423.rs").write_text("pub fn y() {}\n")

        proc = subprocess.run(
            [sys.executable, str(REPO_ROOT / "scripts" / "check-structure.py"), str(root)],
            capture_output=True,
            text=True,
        )
        combined = proc.stdout + "\n" + proc.stderr
        if proc.returncode == 0:
            raise AssertionError("check-structure.py unexpectedly passed on utils.rs/fix_1423.rs")
        for expected in ("utils.rs", "fix_1423.rs"):
            if expected not in combined:
                raise AssertionError(f"Expected {expected!r} in output:\n{combined}")
        print("OK (rejected as expected): structure-banned-names")


def main() -> int:
    cases = [
        (
            "unwrap-in-prod",
            "pub fn f(x: Option<u8>) -> u8 { x.unwrap() }\n",
            "unwrap_used",
            "",
            False,
        ),
        (
            "panic-in-prod",
            'pub fn f() { panic!("boom"); }\n',
            "panic",
            "",
            False,
        ),
        (
            "unreachable-in-prod",
            'pub fn f() { unreachable!("never"); }\n',
            "unreachable",
            "",
            False,
        ),
        (
            "wildcard-import-in-lib",
            "mod inner { pub(crate) fn helper() {} }\nuse inner::*;\npub fn f() { helper(); }\n",
            "wildcard_imports",
            "",
            False,
        ),
        (
            "undocumented-unsafe",
            '#[expect(unsafe_code, reason = "test")]\npub fn f(p: *const u8) -> u8 { unsafe { *p } }\n',
            "undocumented_unsafe_blocks",
            "",
            False,
        ),
        (
            "allow-attribute-without-reason",
            "#[allow(clippy::too_many_lines)]\npub fn f() {}\n",
            "allow_attributes",
            "",
            False,
        ),
        (
            "broken-intra-doc-link",
            "/// See [`DoesNotExist`].\npub fn f() {}\n",
            "broken-intra-doc-links",
            "",
            True,
        ),
        (
            "await-holding-lock",
            "use std::sync::Mutex;\npub async fn f(m: &Mutex<u32>) {\n    let _g = m.lock().expect(\"lock\");\n    std::future::ready(()).await;\n}\n",
            "await_holding_lock",
            "",
            False,
        ),
        (
            "negative-feature-name",
            "pub fn f() {}\n",
            "negative_feature_names",
            "\n[features]\nno-default = []\n",
            False,
        ),
    ]

    for name, src, expected, extra, run_doc in cases:
        run_negative_clippy_case(name, src, expected, extra_manifest=extra, run_doc=run_doc)

    run_negative_structure_case()
    print("All negative tests passed.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
