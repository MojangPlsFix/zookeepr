"""Parsing shared by ci/e2e-coverage.py and ci/ui-coverage.py (ROADMAP M2.X5).

Acceptance files come in two layouts: table rows `| AC-X-nn | Statement | Verify | Test | Source | M |` (and the UI
file's `| ID | Statement | Scenario | Verify | Source | Milestone |`) and heading blocks `#### AC-X-nn · title`
followed by `- **Verify:**` / `- **Milestone:**` bullets. A criterion whose statement starts with `Withdrawn` keeps
its id but is never run (docs/ui/ACCEPTANCE.md §Withdrawn).
"""
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
AC_ID = re.compile(r"\bAC-[A-Z0-9]+-\d+\b")
TASK_ID = re.compile(r"\bM\d\.[A-Z]+\d+\b")
HEADING = re.compile(r"#{2,6} (AC-[A-Z0-9]+-\d+)\b\s*[·—-]?\s*(.*)")
BULLET = re.compile(r"- \*\*(Statement|Verify|Milestone|Test):\*\*\s*(.*)")
TICK = re.compile(r"- \[([ x])\] \*\*(M\d\.[A-Z]+\d+)\*\*")


def cells(line: str) -> list[str]:
    """The cells of a markdown table row; `|` inside backticks or escaped as `\\|` stays in its cell."""
    out, cur, tick, i, s = [], [], False, 0, line.strip()
    while i < len(s):
        c = s[i]
        if c == "\\" and s[i + 1:i + 2] == "|":
            cur.append("|")
            i += 2
            continue
        if c == "`":
            tick = not tick
        if c == "|" and not tick:
            out.append("".join(cur).strip())
            cur = []
        else:
            cur.append(c)
        i += 1
    out.append("".join(cur).strip())
    return out[1:-1]


def milestone(text: str) -> int | None:
    """`M2` → 2 for the first milestone named in a cell (`M2 (steps 1–4), M3` → 2); None when there is none."""
    m = re.search(r"\bM(\d)\b", text or "")
    return int(m.group(1)) if m else None


def milestones(text: str) -> list[int]:
    """Every milestone a cell names, in order (`M2 (mismatch), M5` → [2, 5])."""
    return [int(m) for m in re.findall(r"\bM(\d)\b", text or "")]


def parse_acceptance(text: str, columns: dict[str, int]) -> dict[str, dict]:
    """id → {stmt, verify, ms, line, cells} for both layouts; `columns` maps a field to its table column."""
    out: dict[str, dict] = {}
    cur = None
    for n, line in enumerate(text.splitlines(), 1):
        if line.startswith("| AC-"):
            c = cells(line)
            out[c[0]] = {key: c[col] if col < len(c) else "" for key, col in columns.items()} | {"line": n, "cells": c}
            cur = None
            continue
        m = HEADING.match(line)
        if m:
            cur = m.group(1)
            out[cur] = {"stmt": "", "verify": "", "ms": "", "line": n, "cells": []}
            continue
        if line.startswith("#"):
            cur = None
        elif cur:
            b = BULLET.match(line)
            if b and b.group(1) != "Test":
                key = {"Statement": "stmt", "Verify": "verify", "Milestone": "ms"}[b.group(1)]
                out[cur][key] = b.group(2)
    return out


def withdrawn(ac: dict) -> bool:
    return ac["stmt"].lstrip("*").startswith("Withdrawn")


def tasks(roadmap: str) -> dict[str, bool]:
    """ROADMAP task id → ticked."""
    return {m.group(2): m.group(1) == "x" for m in map(TICK.match, roadmap.splitlines()) if m}


def reached(roadmap: str) -> int:
    """The milestone in progress: the highest one with a ticked task. Its criteria and journeys are enforced per task
    (`due`)."""
    done = [milestone(t) for t, ticked in tasks(roadmap).items() if ticked]
    return max((m for m in done if m is not None), default=0)


def owners(roadmap: str, ident: str) -> list[str]:
    """ROADMAP tasks whose entry line names `ident` (an `E2E-nn` id also matches inside `E2E-20 … E2E-23`)."""
    num = re.fullmatch(r"E2E-(\d+)", ident)
    out = []
    for line in roadmap.splitlines():
        m = TICK.match(line)
        if not m:
            continue
        hit = re.search(rf"\b{re.escape(ident)}\b", line) is not None
        if num and not hit:
            n = int(num.group(1))
            hit = any(int(a) <= n <= int(b) for a, b in re.findall(r"E2E-(\d+)\s*(?:…|\.\.\.?|–)\s*E2E-(\d+)", line))
        if hit:
            out.append(m.group(2))
    return out


def due(ms: int | None, refs: list[str], ticked: dict[str, bool], current: int, every: bool = False) -> bool:
    """Whether work of milestone `ms` is enforced with milestone `current` in progress. Earlier milestones always are,
    later ones never. In `current` itself it is due once its tasks among `refs` are ticked (any of them, or all with
    `every`); with no such task, once every task of `current` is ticked."""
    if ms is None or ms > current:
        return False
    if ms < current:
        return True
    own = [t for t in refs if milestone(t) == ms and t in ticked]
    if own:
        return (all if every else any)(ticked[t] for t in own)
    return all(v for t, v in ticked.items() if milestone(t) == ms)


def section(lines: list[str], start: str, stop: str) -> list[str]:
    """Lines from the heading that starts with `start` up to (not including) the next one starting with `stop`."""
    i = next(n for n, line in enumerate(lines) if line.startswith(start))
    j = next((n for n in range(i + 1, len(lines)) if lines[n].startswith(stop)), len(lines))
    return lines[i:j]


def allowlist(path: Path) -> tuple[set[str], list[str]]:
    """Entries of a shrink-only allow list (one id per line, `#` comments) and duplicate-entry problems."""
    seen: set[str] = set()
    problems = []
    if not path.exists():
        return seen, problems
    for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        entry = line.split("#", 1)[0].strip()
        if not entry:
            continue
        if entry in seen:
            problems.append(f"{path.name}:{n}: {entry} listed twice")
        seen.add(entry)
    return seen, problems
