#!/usr/bin/env python3
"""Compare `cargo mutants --list-files --json` with ci/mutants-scope.toml (D18a, PLAN §Mutation testing).

Fails when
  * cargo-mutants lists a file matching a `must_exclude` glob,
  * an existing file matching `must_include` (and no `must_exclude`) is not listed,
  * a top-level module of an in-scope crate (a crate with an examine glob in .cargo/mutants.toml) matches neither list.
"""
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def glob_re(glob: str) -> re.Pattern:
    """`**/` = any directories (or none), `**` = anything, `*` = within one segment, `?` = one non-slash char."""
    out, i = [], 0
    while i < len(glob):
        if glob.startswith("**/", i):
            out.append("(?:.*/)?")
            i += 3
        elif glob.startswith("**", i):
            out.append(".*")
            i += 2
        elif glob[i] == "*":
            out.append("[^/]*")
            i += 1
        elif glob[i] == "?":
            out.append("[^/]")
            i += 1
        else:
            out.append(re.escape(glob[i]))
            i += 1
    return re.compile("".join(out) + r"\Z")


def matches(globs: list, path: str) -> bool:
    return any(glob_re(g).match(path) for g in globs)


def main() -> int:
    scope = tomllib.loads((ROOT / "ci/mutants-scope.toml").read_text())
    include, exclude = scope["must_include"], scope["must_exclude"]
    cfg = tomllib.loads((ROOT / ".cargo/mutants.toml").read_text())

    proc = subprocess.run(
        ["cargo", "mutants", "--list-files", "--json"], cwd=ROOT, capture_output=True, text=True, check=False
    )
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        print("mutants-scope: `cargo mutants --list-files` failed", file=sys.stderr)
        return 1
    listed = {entry["path"] for entry in json.loads(proc.stdout)}

    errors = []
    for path in sorted(listed):
        if matches(exclude, path):
            errors.append(f"{path}: listed by cargo-mutants but matches must_exclude")

    files = sorted(p.relative_to(ROOT).as_posix() for p in (ROOT / "crates").rglob("*.rs"))
    for path in files:
        if matches(exclude, path):
            continue
        if matches(include, path) and path not in listed:
            errors.append(f"{path}: matches must_include but cargo-mutants does not list it (no `mod` path reaches it, or .cargo/mutants.toml lacks the glob)")

    # Every top-level module of an in-scope crate must be classified, so a new module forces a decision.
    in_scope = {
        m.group(1)
        for glob in cfg.get("examine_globs", [])
        if (m := re.match(r"(crates/[^/]+)/", glob))
    }
    for crate in sorted(in_scope):
        src = ROOT / crate / "src"
        if not src.is_dir():
            continue
        for entry in sorted(src.iterdir()):
            probe = (entry / "mod.rs") if entry.is_dir() else entry
            rel = probe.relative_to(ROOT).as_posix()
            if entry.is_file() and entry.suffix != ".rs":
                continue
            if not (matches(include, rel) or matches(exclude, rel)):
                errors.append(
                    f"{rel.rsplit('/', 1)[0] if entry.is_dir() else rel}: top-level module of an in-scope crate is in "
                    "neither must_include nor must_exclude of ci/mutants-scope.toml (and .cargo/mutants.toml)"
                )

    for e in errors:
        print(f"mutants-scope: {e}", file=sys.stderr)
    if errors:
        return 1
    print(f"mutants-scope: ok ({len(listed)} file(s) in scope)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
