#!/usr/bin/env python3
"""`just e2e-coverage`: the traceability lint of testing/E2E.md §6 and §7 (ROADMAP M2.X5).

  python3 ci/e2e-coverage.py                 lint this checkout at the milestone in progress
  python3 ci/e2e-coverage.py --milestone M3  lint as if M3 were in progress
  python3 ci/e2e-coverage.py --selftest      prove that each rule fails on a seeded violation

Rules (each violation prints `e2e-coverage: <rule>: <message>`):
  known-ids    every AC id in §7.2 and §7.3 is a criterion of docs/acceptance/*.md or docs/ui/ACCEPTANCE.md, and not
               a withdrawn one
  assigned     every criterion of docs/acceptance/*.md whose Verify names e2e, integration, windows or wsl appears in
               §7.2 or §7.3
  counts       the §7.1 counts equal the ones computed from §7.2 and §7.3
  catalogue    §3.1, the per-journey `ACs:` lines of §3.2/§3.3 and the §7.2 rows name the same journeys and ACs
  journey      every journey whose first §3.1 milestone is due has `e2e_<nn>_*` tests declared with `zk_journey!`,
               each with the row's id, platforms out of the row's, one of the row's milestones and a tier the row
               allows (a row without `fast` has only `full` tests; a row with `fast` has at least one fast test);
               together they cover every platform of the row
  pointers     every `Test:` pointer of docs/acceptance/*.md and docs/ui/ACCEPTANCE.md names a file, function, CI
               step or heading that exists, or is listed as unproven in ci/test-pointer-allow.txt (ci/test_pointers.py)
  waiting      a criterion whose Test is `Slice <letter>` has no test yet (docs/acceptance/servers.md): printed as
               pending, not failed
  journey-acs  a journey's tests tag only ACs of its §7.2 row; once its last milestone is due, their union equals
               the row. Until then the ACs still missing are printed as pending, not failed.
A journey's §3.1 milestone is due when earlier than the one in progress or, in it, once every ROADMAP task of that
milestone whose entry names the journey is ticked (none names it: once all its tasks are). WSL platforms (§3.1 `WSL`:
a test with platform `wsl`, run by CI's WSL1 `e2e-wsl`; `WSL2`: platform `wsl2`, run by the local `just win-e2e-wsl2`,
whose recorded result covers them, DECISIONS 2026-12-17) are due once their task (M3.B2) is ticked: until then the
WSL-only journeys (§3.3) and the missing WSL tests of the others are pending.
"""
import re
import sys
import tempfile
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from coverage_common import (  # noqa: E402
    AC_ID, ROOT, cells, due, milestone, milestones, parse_acceptance, owners, reached, section, tasks, withdrawn,
)

import test_pointers  # noqa: E402

CORE_COLUMNS = {"stmt": 1, "verify": 2, "test": 3, "ms": 5}
UI_COLUMNS = {"stmt": 1, "verify": 3, "ms": 5}
WAITING = re.compile(r"Slices? [A-Z]\b")
TRACED = re.compile(r"\b(e2e|integration|windows|wsl)\b", re.I)
PLATFORM = {"L": "linux", "W": "windows", "WSL": "wsl", "WSL2": "wsl2"}
WSL_PLATFORMS = {"wsl", "wsl2"}
WSL_TASK = "M3.B2"
JOURNEY = re.compile(r"zk_journey!\s*\{")
META = re.compile(r'\b(id|milestone|platforms|tier)\s*=\s*"([^"]*)"')
QUOTED_AC = re.compile(r'"(AC-[A-Z0-9]+-\d+)"')


def criteria(root: Path) -> tuple[dict[str, dict], dict[str, dict]]:
    """(docs/acceptance/*.md criteria, docs/ui/ACCEPTANCE.md criteria)."""
    core: dict[str, dict] = {}
    for path in sorted((root / "docs/acceptance").glob("*.md")):
        core.update(parse_acceptance(path.read_text(encoding="utf-8"), CORE_COLUMNS))
    ui = parse_acceptance((root / "docs/ui/ACCEPTANCE.md").read_text(encoding="utf-8"), UI_COLUMNS)
    return core, ui


def rows(lines: list[str]) -> dict[str, list[str]]:
    """`| <id> | <AC list> |` rows of a §7 table: id → AC ids in order."""
    out = {}
    for line in lines:
        if line.startswith("| ") and not line.startswith(("| Journey", "| Assigned", "| ---", "|---")):
            c = cells(line)
            if len(c) >= 2:
                out[c[0]] = AC_ID.findall(c[1])
    return out


def summary(lines: list[str]) -> dict[str, dict]:
    """§3.1: journey id → {platforms, tier, milestones}."""
    out = {}
    for line in lines:
        if line.startswith("| E2E-"):
            c = cells(line)
            platforms = {PLATFORM[p.split()[0]] for p in c[3].split(",") if p.strip()}
            out[c[0]] = {"platforms": platforms, "tier": c[4], "milestones": milestones(c[5])}
    return out


def catalogue_acs(text: str) -> dict[str, list[str]]:
    """§3.2/§3.3: journey id → the ids of its `- **ACs:**` line."""
    out = {}
    for m in re.finditer(r"^#### (E2E-\d+) .*?(?=^#{2,4} )", text, re.M | re.S):
        line = re.search(r"^- \*\*ACs:\*\*(.*)$", m.group(0), re.M)
        if line:
            out[m.group(1)] = AC_ID.findall(line.group(1))
    return out


def journey_tests(root: Path) -> list[dict]:
    """Every `zk_journey! { … }` block under the testkit's tests: its metadata and the AC ids its steps tag."""
    found = []
    for path in sorted((root / "crates/zookeepr-testkit/tests").rglob("*.rs")):
        text = path.read_text(encoding="utf-8")
        for m in JOURNEY.finditer(text):
            i, depth = m.end(), 1
            while depth and i < len(text):
                depth += {"{": 1, "}": -1}.get(text[i], 0)
                i += 1
            block = text[m.start():i]
            name = re.search(r"\bfn\s+(\w+)\s*\(", block)
            code = re.sub(r"//[^\n]*", "", block)
            meta = dict(META.findall(block.split("fn ", 1)[0]))
            found.append(meta | {
                "name": name.group(1) if name else "",
                "acs": set(QUOTED_AC.findall(code)),
                "where": f"{path.relative_to(root).as_posix()}:{text.count(chr(10), 0, m.start()) + 1}",
            })
    return found


def platforms_of(test: dict) -> set[str]:
    return {p.strip() for p in test.get("platforms", "").split(",") if p.strip()}


def lint(root: Path, current: int | None = None) -> tuple[list[str], list[str], list[int]]:
    """(problems, pending notes, [criteria nothing proves, criteria partly proven])."""
    problems: list[str] = []
    pending: list[str] = []
    roadmap = (root / "docs/ROADMAP.md").read_text(encoding="utf-8")
    current = reached(roadmap) if current is None else current
    core, ui = criteria(root)
    e2e_text = (root / "docs/testing/E2E.md").read_text(encoding="utf-8")
    lines = e2e_text.splitlines()
    table72 = rows(section(lines, "### 7.2", "### "))
    table73 = rows(section(lines, "### 7.3", "## "))
    cited72 = {a for acs in table72.values() for a in acs}
    cited73 = {a for acs in table73.values() for a in acs} | set(AC_ID.findall("\n".join(section(lines, "### 7.3", "## "))))

    known = core | ui
    pointer_problems, *unproven = test_pointers.check(root, known)
    problems += pointer_problems
    waiting = [ac for ac, c in core.items() if WAITING.match(c.get("test", "")) and not withdrawn(c)]
    if waiting:
        pending.append(f"{len(waiting)} criteria wait for their test: {', '.join(waiting)}")
    for ac in sorted(cited72 | cited73):
        if ac not in known:
            problems.append(f"known-ids: §7 cites {ac}, which no acceptance file defines")
        elif withdrawn(known[ac]):
            problems.append(f"known-ids: §7 cites {ac}, which is withdrawn")

    traced = {a for a, c in core.items() if not withdrawn(c) and TRACED.search(c["verify"])}
    for ac in sorted(traced - cited72 - cited73):
        problems.append(f"assigned: {ac} ({core[ac]['verify']}) is in neither §7.2 nor §7.3; add it to its suite's row")

    in_journeys = traced & {a for j, acs in table72.items() if j.startswith("E2E-") for a in acs}
    in_int = (traced & {a for j, acs in table72.items() if j.startswith("INT-") for a in acs}) - in_journeys
    want = [len(traced), len(in_journeys), len(in_int), len(traced) - len(in_journeys) - len(in_int)]
    counts = [int(c[1]) for c in map(cells, section(lines, "### 7.1", "### ")) if len(c) == 2 and c[1].isdigit()]
    if counts != want:
        problems.append(f"counts: §7.1 says {counts}, §7.2/§7.3 give {want} (traced, in a journey, INT-only, neither)")

    journeys = summary(section(lines, "### 3.1", "### "))
    listed = catalogue_acs(e2e_text)
    row_ids = {j for j in table72 if j.startswith("E2E-")}
    for jid in sorted(set(journeys) ^ row_ids):
        problems.append(f"catalogue: {jid} is in {'§3.1' if jid in journeys else '§7.2'} only")
    for jid in sorted(row_ids):
        if jid not in listed:
            problems.append(f"catalogue: {jid} has no `- **ACs:**` line in §3")
        elif set(listed[jid]) != set(table72[jid]):
            only3 = sorted(set(listed[jid]) - set(table72[jid]))
            only7 = sorted(set(table72[jid]) - set(listed[jid]))
            problems.append(f"catalogue: {jid}'s §3 ACs and §7.2 row differ (§3 only: {only3}; §7.2 only: {only7})")

    ticked = tasks(roadmap)
    tests = journey_tests(root)
    by_id: dict[str, list[dict]] = defaultdict(list)
    for t in tests:
        by_id[t.get("id", "")].append(t)
        nn = t.get("id", "").removeprefix("E2E-")
        if t.get("id") not in journeys:
            problems.append(f"journey: {t['where']}: `{t['name']}` declares {t.get('id')!r}, which §3.1 does not list")
            continue
        row = journeys[t["id"]]
        if not re.fullmatch(rf"e2e_{nn}_\w+", t["name"]):
            problems.append(f"journey: {t['where']}: `{t['name']}` must be named e2e_{nn}_<what>")
        if not platforms_of(t) <= row["platforms"]:
            problems.append(f"journey: {t['where']}: `{t['name']}` platforms {t.get('platforms')!r}, §3.1 says "
                            f"{','.join(sorted(row['platforms']))}")
        if milestone(t.get("milestone", "")) not in row["milestones"]:
            problems.append(f"journey: {t['where']}: `{t['name']}` milestone {t.get('milestone')!r} is not one of "
                            f"§3.1's {['M%d' % m for m in row['milestones']]}")
        if t.get("tier") not in ("fast", "full") or (t["tier"] == "full") != t["name"].endswith("_full"):
            problems.append(f"journey: {t['where']}: `{t['name']}` tier {t.get('tier')!r} (fast|full, `_full` suffix)")
        elif t["tier"] == "fast" and "fast" not in row["tier"]:
            problems.append(f"journey: {t['where']}: `{t['name']}` is fast, §3.1 runs {t['id']} {row['tier']!r}")
        extra = sorted(t["acs"] - set(table72.get(t["id"], [])))
        if extra:
            problems.append(f"journey-acs: {t['where']}: `{t['name']}` tags {extra}, which {t['id']}'s §7.2 row lacks")

    for jid, row in sorted(journeys.items()):
        if not row["milestones"]:
            problems.append(f"catalogue: {jid} has no milestone in §3.1")
            continue
        mine_tasks = owners(roadmap, jid)
        done = [m for m in row["milestones"] if due(m, mine_tasks, ticked, current, every=True)]
        wsl_due = bool(ticked.get(WSL_TASK))
        if row["platforms"] <= WSL_PLATFORMS and not wsl_due:
            if done:
                pending.append(f"{jid} (WSL only) is due once {WSL_TASK} (the WSL jobs) is ticked")
            continue
        if row["milestones"][0] not in done:
            continue
        mine = by_id.get(jid, [])
        if not mine:
            problems.append(f"journey: {jid} (M{row['milestones'][0]}, reached) has no e2e_{jid[4:]}_* test")
            continue
        if "fast" in row["tier"] and not any(t.get("tier") == "fast" for t in mine):
            problems.append(f"journey: {jid} runs {row['tier']!r} in §3.1 but has no fast test")
        lacking = row["platforms"] - set().union(*map(platforms_of, mine))
        later = lacking & WSL_PLATFORMS if not wsl_due else set()
        if later:
            pending.append(f"{jid}: its {', '.join(sorted(later))} test(s) are due once {WSL_TASK} is ticked")
        if lacking - later:
            problems.append(f"journey: {jid} (M{row['milestones'][0]}, reached) has no test for {sorted(lacking - later)}")
        missing = [a for a in table72.get(jid, []) if not any(a in t["acs"] for t in mine)]
        if not missing:
            continue
        last = row["milestones"][-1]
        if last in done:
            problems.append(f"journey-acs: {jid} (last milestone M{last}, reached) tags none of {missing}")
        else:
            later = [m for m in row["milestones"] if m not in done]
            pending.append(f"{jid}: {len(missing)} AC(s) of its row wait for M{later[0]}: {', '.join(missing)}")
    return problems, pending, unproven


def report(problems: list[str], pending: list[str], unproven: list[int], current: int) -> int:
    for p in pending:
        print(f"e2e-coverage: pending: {p}")
    for p in problems:
        print(f"e2e-coverage: {p}", file=sys.stderr)
    if problems:
        print(f"e2e-coverage: {len(problems)} problem(s) at M{current}", file=sys.stderr)
        return 1
    print(f"e2e-coverage: ok at M{current} ({len(pending)} pending; {unproven[0]} criteria unproven and {unproven[1]} "
          f"partly proven, {test_pointers.ALLOW})")
    return 0


SLICED = ("| AC-CORE-03 | unit only | unit | `t` |", "| AC-CORE-03 | unit only | unit | Slice B, H |")
FIXTURE = {
    "justfile": "a-recipe:\n    true\n",
    ".github/workflows/w.yml": "jobs:\n  job:\n    steps:\n      - name: a step\n        run: x\n",
    "docs/checklists/c.md": "## Two words\n",
    "crates/x/tests/x.rs": "mod inner;\n#[test]\nfn proves_it() {}\n",
    "crates/x/tests/x/inner.rs": "fn in_a_module() {}\n",
    "ci/test-pointer-allow.txt": "# unproven\n",
    "docs/ROADMAP.md": "- [x] **M1.X9** journeys\n- [ ] **M2.X1** later\n",
    "docs/acceptance/a.md": (
        "| ID | Statement | Verify | Test | Source | M |\n|---|---|---|---|---|---|\n"
        "| AC-CORE-01 | keeps running | e2e | `t` | D1 | M1 |\n"
        "| AC-CORE-02 | `a \\| b` in a cell | integration | `t` | D1 | M1 |\n"
        "| AC-CORE-03 | unit only | unit | `t` | D1 | M1 |\n"
        "| AC-CORE-04 | Withdrawn (scope review). | — | — | — | — |\n"
        "\n#### AC-PTY-01 · heading form\n- **Statement:** x\n- **Verify:** windows\n- **Milestone:** M1\n"
    ),
    "docs/ui/ACCEPTANCE.md": (
        "| ID | Statement | Scenario | Verify | Source | Milestone |\n|---|---|---|---|---|---|\n"
        "| AC-TRAY-01 | closes to tray | `c3-main` | unit | D9 | M1 |\n"
    ),
    "docs/testing/E2E.md": (
        "### 3.1 Summary\n\n| ID | Journey | Processes | Platforms | Tier | Milestone |\n|---|---|---|---|---|---|\n"
        "| E2E-03 | close | APP | L, W, WSL | fast | M1 |\n"
        "| E2E-04 | crash | APP | L | fast (one crash) / full | M1 (step 1), M3 |\n"
        "| E2E-20 | wsl | APP | WSL | full | M1 |\n"
        "\n### 3.2 Journeys\n\n#### E2E-03 · close\n- **ACs:** AC-CORE-01, AC-TRAY-01.\n"
        "\n#### E2E-04 · crash\n- **ACs:** AC-CORE-02, AC-PTY-01.\n"
        "\n#### E2E-20 · wsl\n- **ACs:** AC-PTY-01.\n"
        "\n## 7. Traceability\n\n### 7.1 Counts\n\n| | Criteria |\n|---|---|\n| traced | 3 |\n| journey | 3 |\n"
        "| int | 0 |\n| neither | 0 |\n\n### 7.2 Journey and suite\n\n| Journey / suite | Acceptance criteria |\n"
        "|---|---|\n| E2E-03 | AC-CORE-01, AC-TRAY-01 |\n| E2E-04 | AC-CORE-02, AC-PTY-01 |\n"
        "| E2E-20 | AC-PTY-01 |\n\n### 7.3 Criteria\n\n| Assigned to | Criteria |\n|---|---|\n\n## 8. Decisions\n"
    ),
    "crates/zookeepr-testkit/tests/journeys/e2e_03.rs": (
        'zk_journey! {\n    id = "E2E-03", milestone = "M1", platforms = "linux,windows", tier = "fast",\n'
        '    fn e2e_03_close(j) {\n        // AC-CORE-02 only in a comment\n'
        '        j.step("close", &["AC-CORE-01"], || { if true { } });\n'
        '        j.step("tray", &["AC-TRAY-01"], || {});\n    }\n}\n'
    ),
    "crates/zookeepr-testkit/tests/journeys/e2e_04.rs": (
        'zk_journey! {\n    id = "E2E-04", milestone = "M1", platforms = "linux", tier = "fast",\n'
        '    fn e2e_04_crash(j) { j.step("kill", &["AC-CORE-02"], || {}); }\n}\n'
    ),
}


def selftest() -> int:
    failures = []

    def run(edits: dict[str, tuple[str, str]], expect: str | None, current: int | None = None,
            absent: str | None = None) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for rel, text in FIXTURE.items():
                if rel in edits:
                    old, new = edits[rel]
                    if old not in text:
                        failures.append(f"fixture edit {old!r} does not apply to {rel}")
                    text = text.replace(old, new)
                (root / rel).parent.mkdir(parents=True, exist_ok=True)
                (root / rel).write_text(text, encoding="utf-8")
            problems, pending, _ = lint(root, current)
        label = expect or "a clean tree"
        if expect is None and problems:
            failures.append(f"a clean tree reported {problems}")
        elif expect is not None and not any(p.startswith(expect) for p in problems):
            failures.append(f"{label} was not reported (got {problems})")
        if absent is not None and any(p.startswith(absent) for p in problems):
            failures.append(f"{absent!r} was reported before it is due (got {problems})")
        if expect is None and current is None and not any("E2E-20" in p for p in pending):
            failures.append(f"the WSL-only journey was not pending before {WSL_TASK} (got {pending})")
        if expect is None and current is None and not any(p.startswith("E2E-03: its wsl test") for p in pending):
            failures.append(f"E2E-03's WSL test was not pending before {WSL_TASK} (got {pending})")
        if expect is None and current is None and not any(p.startswith("E2E-04: 1 AC") for p in pending):
            failures.append(f"E2E-04's M3 part was not pending (got {pending})")
        if (SLICED in edits.values()) != any(p.startswith("1 criteria wait for their test: AC-CORE-03") for p in pending):
            failures.append(f"a criterion without a test yet is pending, and only that one (got {pending})")

    e2e = "docs/testing/E2E.md"
    run({}, None)
    run({"docs/acceptance/a.md": SLICED}, None)
    run({e2e: ("| E2E-03 | AC-CORE-01, AC-TRAY-01 |", "| E2E-03 | AC-CORE-01, AC-TRAY-01, AC-CORE-09 |")},
        "known-ids: §7 cites AC-CORE-09")
    run({e2e: ("| E2E-20 | AC-PTY-01 |", "| E2E-20 | AC-PTY-01, AC-CORE-04 |")}, "known-ids: §7 cites AC-CORE-04")
    run({"docs/acceptance/a.md": ("| AC-CORE-03 | unit only | unit |", "| AC-CORE-03 | unit only | unit; wsl (manual) |")},
        "assigned: AC-CORE-03")
    run({e2e: ("| traced | 3 |", "| traced | 4 |")}, "counts:")
    run({e2e: ("- **ACs:** AC-CORE-01, AC-TRAY-01.", "- **ACs:** AC-CORE-01.")}, "catalogue: E2E-03's §3 ACs")
    run({e2e: ("| E2E-20 | wsl | APP | WSL | full | M1 |\n", "")}, "catalogue: E2E-20 is in §7.2 only")
    j03 = "crates/zookeepr-testkit/tests/journeys/e2e_03.rs"
    run({j03: ('id = "E2E-03"', 'id = "E2E-09"')}, "journey: crates/zookeepr-testkit/tests/journeys/e2e_03.rs:1")
    run({j03: ("fn e2e_03_close", "fn e2e_3_close")}, "journey: crates/zookeepr-testkit/tests/journeys/e2e_03.rs:1: `e2e_3_close` must be named")
    run({j03: ('platforms = "linux,windows"', 'platforms = "linux"')}, "journey: E2E-03 (M1, reached) has no test for ['windows']")
    run({j03: ('platforms = "linux,windows"', 'platforms = "linux,windows,wsl2"')}, "journey: crates/zookeepr-testkit/tests/journeys/e2e_03.rs:1: `e2e_03_close` platforms")
    run({j03: ('milestone = "M1"', 'milestone = "M2"')}, "journey: crates/zookeepr-testkit/tests/journeys/e2e_03.rs:1: `e2e_03_close` milestone")
    run({j03: ('tier = "fast"', 'tier = "full"')}, "journey: crates/zookeepr-testkit/tests/journeys/e2e_03.rs:1: `e2e_03_close` tier")
    run({j03: ('tier = "fast",\n    fn e2e_03_close', 'tier = "full",\n    fn e2e_03_close_full')}, "journey: E2E-03 runs 'fast'")
    run({e2e: ("| E2E-03 | close | APP | L, W, WSL | fast | M1 |", "| E2E-03 | close | APP | L, W, WSL | full | M1 |")},
        "journey: crates/zookeepr-testkit/tests/journeys/e2e_03.rs:1: `e2e_03_close` is fast")
    run({j03: ("zk_journey!", "not_a_journey!")}, "journey: E2E-03 (M1, reached) has no e2e_03_* test")
    run({j03: ('&["AC-TRAY-01"]', '&["AC-TRAY-01", "AC-CORE-03"]')}, "journey-acs: crates/zookeepr-testkit/tests/journeys/e2e_03.rs:1: `e2e_03_close` tags ['AC-CORE-03']")
    run({j03: ('&["AC-TRAY-01"]', "&[]")}, "journey-acs: E2E-03 (last milestone M1, reached) tags none of ['AC-TRAY-01']")
    run({}, "journey-acs: E2E-04 (last milestone M3, reached)", current=3)
    m3 = "- [ ] **M2.X1** later\n- [ ] **M3.X4** E2E-04 steps 2–5\n- [ ] **M3.Y1** other\n"
    acs04 = "journey-acs: E2E-04 (last milestone M3, reached)"
    run({"docs/ROADMAP.md": ("- [ ] **M2.X1** later\n", m3)}, None, current=3, absent=acs04)
    run({"docs/ROADMAP.md": ("- [ ] **M2.X1** later\n", m3.replace("[ ] **M3.X4", "[x] **M3.X4"))}, acs04, current=3)
    run({"docs/ROADMAP.md": ("- [ ] **M2.X1** later\n", "- [ ] **M3.Y1** other\n")}, None, current=3, absent=acs04)
    run({"docs/ROADMAP.md": ("- [ ] **M2.X1** later\n", "- [x] **M3.Y1** other\n")}, acs04)
    def pointer(test: str, allow: str = "") -> dict[str, tuple[str, str]]:
        return {"docs/acceptance/a.md": ("| AC-CORE-03 | unit only | unit | `t` |", f"| AC-CORE-03 | unit only | unit | {test} |"),
                "ci/test-pointer-allow.txt": ("# unproven\n", f"# unproven\n{allow}")}

    good = ("`…/tests/x.rs::tests::proves_it`, `::in_a_module`; `justfile::a-recipe`; `.github/workflows/w.yml::job/a step`; "
            "`docs/checklists/c.md#two-words`; `docs/checklists/c.md §Two Words`; rule `not-a-pointer`")
    run(pointer(good), None)
    for test, why in [
        ("`crates/x/tests/gone.rs::proves_it`", "no file"),
        ("`crates/x/tests/x.rs::gone_test`", "has no `gone_test`"),
        ("`crates/x/tests/x.rs::proves_it`, `::gone_too`", "has no `gone_too`"),
        ("`.github/workflows/w.yml::job/gone step`", "has no `job/gone step`"),
        ("`justfile::gone-recipe`", "has no `gone-recipe`"),
        ("`docs/checklists/c.md#gone`", "has no `gone`"),
        ("`docs/checklists/c.md §Gone`", "has no heading"),
    ]:
        run(pointer(test), "pointers: AC-CORE-03")
    entry = "AC-CORE-03 `justfile::gone-recipe`".replace("`", "")
    run(pointer("`justfile::gone-recipe`", f"{entry}  # nothing yet\n"), None)
    run(pointer("`justfile::a-recipe`", f"{entry}  # nothing yet\n"), "pointers: ci/test-pointer-allow.txt")
    run(pointer("`justfile::a-recipe` (partly)", "AC-CORE-03 partial  # half\n"), None)
    run(pointer("`justfile::a-recipe` (partly)"), "pointers: AC-CORE-03: Test says")
    run(pointer("`justfile::a-recipe`", "AC-CORE-03 partial  # half\n"), "pointers: ci/test-pointer-allow.txt: `AC-CORE-03 partial`")
    wsl_ticked = {"docs/ROADMAP.md": ("- [ ] **M2.X1** later\n", f"- [x] **{WSL_TASK}** WSL jobs\n")}
    run(wsl_ticked, "journey: E2E-20 (M1, reached) has no e2e_20_* test")
    run(wsl_ticked, "journey: E2E-03 (M1, reached) has no test for ['wsl']")
    for f in failures:
        print(f"e2e-coverage: selftest: {f}", file=sys.stderr)
    if failures:
        return 1
    print("e2e-coverage: selftest ok")
    return 0


def main(argv: list[str]) -> int:
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")  # messages quote § and — (Windows consoles: cp1252)
    if "--selftest" in argv:
        return selftest()
    current = None
    if "--milestone" in argv:
        current = milestone(argv[argv.index("--milestone") + 1])
    problems, pending, unproven = lint(ROOT, current)
    roadmap = (ROOT / "docs/ROADMAP.md").read_text(encoding="utf-8")
    return report(problems, pending, unproven, reached(roadmap) if current is None else current)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
