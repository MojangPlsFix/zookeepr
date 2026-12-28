#!/usr/bin/env python3
"""Compare `cargo mutants --list-files --json` with ci/mutants-scope.toml (D18a, PLAN §Mutation testing).

    ci/mutants-scope-check.py [--config PATH] [--root DIR]

`--config` checks another cargo-mutants config instead of .cargo/mutants.toml (ci/tests/mutants_scope.sh runs the
negative fixtures that way); `--root` checks another tree (its ci/mutants-scope.toml and .cargo/mutants.toml).

Fails when
  * `exclude_globs` lacks a `config_must_exclude` glob of the manifest (a D18a out-of-scope category came back in),
  * an `exclude_globs` glob swallows an existing `must_include` file (logic excluded by accident),
  * cargo-mutants lists a file matching a `must_exclude` glob,
  * an existing file matching `must_include` (and no `must_exclude`) is not listed,
  * a top-level module of an in-scope crate (a crate with an examine glob in .cargo/mutants.toml) matches neither list,
  * a file of the app's `src/vm/` has a `use gpui` line or a `gpui::` path (view models stay GPUI-free),
  * a glob of ci/mutants-critical.txt or ci/mutants-weekly.txt matches no listed file (a renamed module would silently leave the
    gate of the pull request, or be tested in parts only).
"""
import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GPUI = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+(?:::)?gpui\b|\bgpui::")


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
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--config", type=Path, help="cargo-mutants config to check (default: <root>/.cargo/mutants.toml)")
    ap.add_argument("--root", type=Path, default=ROOT, help="tree to check (default: this repository)")
    args = ap.parse_args()
    root = args.root.resolve()
    config = args.config.resolve() if args.config else root / ".cargo/mutants.toml"

    scope = tomllib.loads((root / "ci/mutants-scope.toml").read_text())
    include, exclude = scope["must_include"], scope["must_exclude"]
    cfg = tomllib.loads(config.read_text())

    cmd = ["cargo", "mutants", "--list-files", "--json"]
    if args.config:
        cmd += ["--config", str(config)]
    proc = subprocess.run(cmd, cwd=root, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        print("mutants-scope: `cargo mutants --list-files` failed", file=sys.stderr)
        return 1
    listed = {entry["path"] for entry in json.loads(proc.stdout)}

    errors = []
    files = sorted(p.relative_to(root).as_posix() for p in (root / "crates").rglob("*.rs"))

    config_globs = cfg.get("exclude_globs", [])
    for glob in scope.get("config_must_exclude", []):
        if glob not in config_globs:
            errors.append(f"{glob}: out-of-scope category missing from exclude_globs of {config.name} (config_must_exclude)")
    for glob in config_globs:
        swallowed = [f for f in files if matches([glob], f) and matches(include, f) and not matches(exclude, f)]
        if swallowed:
            errors.append(f"{glob}: exclude_globs entry excludes in-scope logic, e.g. {swallowed[0]} (must_include)")

    for path in sorted(listed):
        if matches(exclude, path):
            errors.append(f"{path}: listed by cargo-mutants but matches must_exclude")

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
        src = root / crate / "src"
        if not src.is_dir():
            continue
        for entry in sorted(src.iterdir()):
            probe = (entry / "mod.rs") if entry.is_dir() else entry
            rel = probe.relative_to(root).as_posix()
            if entry.is_file() and entry.suffix != ".rs":
                continue
            if not (matches(include, rel) or matches(exclude, rel)):
                errors.append(
                    f"{rel.rsplit('/', 1)[0] if entry.is_dir() else rel}: top-level module of an in-scope crate is in "
                    "neither must_include nor must_exclude of ci/mutants-scope.toml (and .cargo/mutants.toml)"
                )

    for vm in sorted((root / "crates/zookeepr-app/src/vm").rglob("*.rs")):
        for no, line in enumerate(vm.read_text().splitlines(), 1):
            if GPUI.search(line):
                errors.append(f"{vm.relative_to(root).as_posix()}:{no}: a view model imports gpui (vm/ stays GPUI-free)")

    for name in ("ci/mutants-critical.txt", "ci/mutants-weekly.txt"):
        for line in (root / name).read_text().splitlines():
            glob = line.split("#")[0].strip()
            if glob and not any(glob_re(glob).match(path) for path in listed):
                errors.append(f"{glob}: {name} names no file that cargo-mutants mutates")

    for e in errors:
        print(f"mutants-scope: {e}", file=sys.stderr)
    if errors:
        return 1
    print(f"mutants-scope: ok ({len(listed)} file(s) in scope)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
