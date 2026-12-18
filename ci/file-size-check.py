#!/usr/bin/env python3
"""AGENTS.md "Keep files under 32 KB", enforced as a ratchet.

Every Rust source under crates/ must stay at or below LIMIT bytes. Files that were already larger when the check was
introduced are listed in ci/file-size-allow.txt with their size at that time as a cap: they may shrink but never grow,
and an entry whose file is back under the limit (or gone) must be removed, so the list only ever gets shorter.
Generated bindgen output is exempt.
"""

import subprocess
import sys
from pathlib import Path

LIMIT = 32 * 1024
ALLOW = Path("ci/file-size-allow.txt")
GENERATED = {"crates/ghostty-vt-sys/src/bindings_linux.rs", "crates/ghostty-vt-sys/src/bindings_windows.rs"}


def allowlist() -> dict[str, int]:
    caps = {}
    for n, line in enumerate(ALLOW.read_text().splitlines(), 1):
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        size, path = line.split(maxsplit=1)
        if path in caps:
            sys.exit(f"{ALLOW}:{n}: {path} listed twice")
        caps[path] = int(size)
    return caps


def main() -> int:
    files = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "crates/**/*.rs"],
        check=True, capture_output=True, text=True,
    ).stdout.split()
    caps = allowlist()
    problems = []
    for path in sorted(set(files)):
        p = Path(path)
        if path in GENERATED or not p.exists():
            continue
        size = p.stat().st_size
        cap = caps.get(path)
        if cap is None and size > LIMIT:
            problems.append(f"{path}: {size} bytes > {LIMIT} (AGENTS.md: keep files under 32 KB; split it)")
        elif cap is not None and size > cap:
            problems.append(f"{path}: {size} bytes > its allowlisted cap {cap} (split it instead of growing it)")
    for path, cap in caps.items():
        p = Path(path)
        if not p.exists() or p.stat().st_size <= LIMIT:
            problems.append(f"{ALLOW}: {path} is gone or under {LIMIT} bytes now; remove its entry")
    for line in problems:
        print(f"file-size: {line}")
    if problems:
        return 1
    print(f"file-size: ok ({len(caps)} allowlisted file(s) still over {LIMIT} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
