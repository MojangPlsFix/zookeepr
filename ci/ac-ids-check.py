#!/usr/bin/env python3
"""Every acceptance criterion id is defined once (AC-BUILD-28, docs/RULES.md `ac-id-duplicate`).

  python3 ci/ac-ids-check.py              fail when an `AC-<AREA>-<nn>` is defined more than once
  python3 ci/ac-ids-check.py --next AREA  print the next free id of AREA (`just ac-next RESUME`)
  python3 ci/ac-ids-check.py --selftest

A definition is a table row starting `| AC-…` or a heading `#### AC-… · title` in docs/acceptance/*.md or
docs/ui/ACCEPTANCE.md (ci/coverage_common.py reads the same two layouts); `AC-X-12a` is an id of its own. Parallel
agents used to claim the same next id on their branches (AC-AGENT-47, AC-RESUME-30/31, AC-PKG-27), so `--next` takes
one above the highest id of the area in this checkout *and* on every local and fetched branch; the merge of two
branches that still collide fails here (pre-commit, pre-merge-commit and CI's test-policy job).
"""
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ("docs/acceptance", "docs/ui/ACCEPTANCE.md")
DEFINITION = re.compile(r"^(?:\| *|#{2,6} )(AC-([A-Z0-9]+)-(\d+)[a-z]?)\b")
AREA = re.compile(r"[A-Z0-9]+")


def definitions(files: dict[str, str]) -> dict[str, list[str]]:
    """id → every `path:line` that defines it, in file order."""
    out: dict[str, list[str]] = {}
    for path, text in files.items():
        for n, line in enumerate(text.splitlines(), 1):
            m = DEFINITION.match(line)
            if m:
                out.setdefault(m.group(1), []).append(f"{path}:{n}")
    return out


def duplicates(defs: dict[str, list[str]]) -> list[str]:
    return [f"{ac} is defined {len(at)} times: {', '.join(at)}; renumber the newer one (`just ac-next "
            f"{ac.split('-')[1]}`)" for ac, at in sorted(defs.items()) if len(at) > 1]


def parts(ac: str) -> tuple[str, int]:
    """`AC-PKG-27a` → ("PKG", 27)."""
    _, area, num = ac.split("-", 2)
    return area, int(re.match(r"\d+", num).group(0))


def next_id(area: str, ids: set[str]) -> str:
    """One above the highest number of `area` among `ids`, two digits at least (AC-PKG-29 → AC-PKG-30)."""
    nums = [n for a, n in map(parts, ids) if a == area]
    return f"AC-{area}-{max(nums, default=0) + 1:02d}"


def checkout_files(root: Path) -> dict[str, str]:
    paths = sorted((root / SOURCES[0]).glob("*.md")) + [root / SOURCES[1]]
    return {str(p.relative_to(root)): p.read_text(encoding="utf-8") for p in paths if p.is_file()}


def branch_ids(root: Path, area: str) -> dict[str, str]:
    """id → one branch that defines it, over every local and remote-tracking branch."""
    refs = subprocess.run(["git", "for-each-ref", "--format=%(refname:short)", "refs/heads", "refs/remotes"],
                          cwd=root, capture_output=True, text=True).stdout.split()
    refs = [r for r in refs if not r.endswith("/HEAD")]
    if not refs:
        return {}
    r = subprocess.run(["git", "grep", "-o", "-E", rf"^(\| *|#{{2,6}} )AC-{area}-[0-9]+[a-z]?\b", *refs, "--",
                        *SOURCES], cwd=root, capture_output=True, text=True)
    found: dict[str, str] = {}
    for line in r.stdout.splitlines():
        ref, _, text = line.split(":", 2)  # `<ref>:<path>:<match>`
        m = DEFINITION.match(text)
        if m:
            found.setdefault(m.group(1), ref)
    return found


def main_next(root: Path, area: str) -> int:
    if not AREA.fullmatch(area):
        print(f"ac-ids: `{area}` is not an area (upper-case letters and digits, e.g. RESUME)", file=sys.stderr)
        return 2
    here = set(definitions(checkout_files(root)))
    elsewhere = branch_ids(root, area)
    nxt = next_id(area, here | set(elsewhere))
    if nxt == f"AC-{area}-01":
        print(f"ac-ids: no AC-{area}-nn exists yet; {nxt} starts a new area", file=sys.stderr)
    floor = parts(next_id(area, here))[1]
    claimed = sorted((i for i in elsewhere if i not in here and parts(i)[1] >= floor), key=lambda i: parts(i)[1])
    if claimed:
        print(f"ac-ids: other branches already claim {', '.join(f'{i} ({elsewhere[i]})' for i in claimed)}",
              file=sys.stderr)
    print(nxt)
    return 0


def main_check(root: Path) -> int:
    defs = definitions(checkout_files(root))
    problems = duplicates(defs)
    for p in problems:
        print(f"ac-ids: {p}", file=sys.stderr)
    if problems:
        print(f"ac-ids: {len(problems)} duplicate id(s)", file=sys.stderr)
        return 1
    print(f"ac-ids: ok ({len(defs)} ids, each defined once)")
    return 0


def selftest() -> int:
    failures = []
    files = {
        "docs/acceptance/a.md": "| AC-CORE-01 | x | e2e |\n#### AC-PTY-02 · heading\n- see AC-CORE-01\n",
        "docs/ui/ACCEPTANCE.md": "| AC-TOK-01 | x |\n| AC-CORE-01a | suffix is its own id |\n",
    }
    defs = definitions(files)
    if duplicates(defs):
        failures.append(f"a clean tree reported duplicates: {duplicates(defs)}")
    if defs.get("AC-PTY-02") != ["docs/acceptance/a.md:2"]:
        failures.append(f"heading definition not found: {defs.get('AC-PTY-02')}")
    if "AC-CORE-01" in defs and len(defs["AC-CORE-01"]) != 1:
        failures.append("a mention in prose counted as a definition")
    files["docs/ui/ACCEPTANCE.md"] += "#### AC-PTY-02 — the same id, claimed on another branch\n"
    files["docs/acceptance/a.md"] += "| AC-CORE-01 | twice in one file |\n"
    got = duplicates(definitions(files))
    if len(got) != 2 or "docs/ui/ACCEPTANCE.md:3" not in got[1] or "docs/acceptance/a.md:4" not in got[0]:
        failures.append(f"duplicates across files and within a file not both reported: {got}")
    if next_id("PKG", {"AC-PKG-09", "AC-PKG-29", "AC-PKG-3", "AC-CORE-77"}) != "AC-PKG-30":
        failures.append("next_id PKG is not one above the highest PKG id")
    if next_id("NEW", {"AC-PKG-29"}) != "AC-NEW-01":
        failures.append("next_id of a new area is not 01")
    if next_id("CORE", {"AC-CORE-99", "AC-CORE-100a"}) != "AC-CORE-101":
        failures.append("next_id ignores a suffixed id or three digits")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "docs/acceptance").mkdir(parents=True)
        (root / "docs/acceptance/a.md").write_text("| AC-CORE-07 | x |\n")
        for args in (["init", "-q", "-b", "agent/other"], ["add", "."], ["commit", "-q", "-m", "x"]):
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.hooksPath=/dev/null", *args],
                           cwd=root, check=True)
        if branch_ids(root, "CORE") != {"AC-CORE-07": "agent/other"}:
            failures.append(f"an id on another branch not found: {branch_ids(root, 'CORE')}")
    for f in failures:
        print(f"ac-ids: selftest: {f}", file=sys.stderr)
    if failures:
        return 1
    print("ac-ids: selftest ok")
    return 0


def main(argv: list[str]) -> int:
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    if "--selftest" in argv:
        return selftest()
    if "--next" in argv:
        i = argv.index("--next")
        if i + 1 >= len(argv):
            print("ac-ids: --next needs an area (e.g. RESUME)", file=sys.stderr)
            return 2
        return main_next(ROOT, argv[i + 1].upper())
    return main_check(ROOT)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
