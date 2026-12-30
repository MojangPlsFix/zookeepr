#!/usr/bin/env python3
"""The files the code keeps in zookeepr's folders are among those its uninstallers take away.

`dist/install.sh`, `ssh-remove.sh` and `dist/install.ps1` each list what is ours; what is not on a list stays behind
after a removal. The names come from the code, so that the next state file cannot be forgotten.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ("crates/zookeepr/src", "crates/zookeepr-app/src", "crates/zookeepr-proto/src")
# A file the code names: a `…FILE…` constant, or a name joined to the state folder.
NAMES = re.compile(r'const \w*FILE\w*: &str = "([\w.-]+\.json)"|\bstate\s*\.join\("([\w.-]+\.json)"\)')
# Not in zookeepr's folders: written by the installers into the program's folder, which they remove by itself; the hook in
# Copilot's folder, which `zookeepr agent hooks remove` takes out for them.
ELSEWHERE = {"install-options.json", "zookeepr-session.json"}
# Each list: the file, and the text that stands between which the names are.
LISTS = (
    ("dist/install.sh", r"^ours\(\) \{$(.*?)^\}$"),
    ("crates/zookeepr-app/assets/ssh-remove.sh", r"^ours\(\) \{$(.*?)^\}$"),
    ("dist/install.ps1", r"^ours\(\) \{$(.*?)^\}$"),
    ("dist/install.ps1", r"^\$OwnNames = (.*?)\n\n"),
)


def state_files() -> set[str]:
    found = set()
    for source in SOURCES:
        for path in (ROOT / source).rglob("*.rs"):
            if path.stem.endswith("tests") or "tests" in path.relative_to(ROOT / source).parts:
                continue
            for match in NAMES.finditer(path.read_text(encoding="utf-8")):
                found.add(match[1] or match[2])
    return found - ELSEWHERE


def main() -> int:
    names = state_files()
    if "core.json" not in names:
        print("owned-files-check: found no state files in the code", file=sys.stderr)
        return 1
    failed = False
    for file, pattern in LISTS:
        text = (ROOT / file).read_text(encoding="utf-8").replace("\r\n", "\n")
        block = re.search(pattern, text, re.MULTILINE | re.DOTALL)
        if block is None:
            print(f"{file}: the list of our files is gone ({pattern})", file=sys.stderr)
            failed = True
            continue
        missing = sorted(name for name in names if not re.search(rf"(?<![\w-]){re.escape(name)}\*", block[1]))
        if missing:
            print(f"{file}: not listed as ours: {', '.join(f'{name}*' for name in missing)}", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
