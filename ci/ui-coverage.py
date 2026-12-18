#!/usr/bin/env python3
"""`just ui-coverage`: the UI traceability lint of docs/ui/TEST-PLAN.md §6 (ROADMAP M2.X5).

  python3 ci/ui-coverage.py                 lint this checkout at the milestone in progress
  python3 ci/ui-coverage.py --milestone M3  lint as if M3 were in progress
  python3 ci/ui-coverage.py --selftest      prove that each rule fails on a seeded violation

A criterion is due when its milestone is earlier than the one in progress or, in the milestone in progress, once a
ROADMAP task its Source column names is ticked (one naming no task of it: once all its tasks are ticked). A scenario is
due for a criterion when its `Avail.` milestone is, by the same rule.

Rules (each violation prints `ui-coverage: <rule>: <message>`):
  tests       every criterion of docs/ui/ACCEPTANCE.md that is due and whose primary method is not
              `manual` or `bench` has a `fn ac_<area>_<nn>…` test under crates/zookeepr-app (one name may list
              several numbers: `ac_modal_22_23_24_…`)
  unknown     every `fn ac_<area>_<nn>…` names a criterion of docs/ui/ACCEPTANCE.md that is not withdrawn
  scenarios   every scenario id a criterion names is in ACCEPTANCE §Scenarios
  fixtures    every scenario that a due criterion names and that is due for it has
              `tests/ui/fixtures/scenarios/<id>.toml`; every fixture file is a §Scenarios id, its `id` is its file
              name and its `available` equals ACCEPTANCE's `Avail.`
  available   every criterion names at least one scenario available at its own milestone ("all mockup scenarios"
              rows: at least one mockup scenario they do not exclude)
  allowlist   ci/ui-coverage-allow.txt lists the criteria (AC ids) and scenarios (fixture ids) that were missing when
              the lint was introduced. It only shrinks: an entry that is covered now, or no longer in scope, fails
              until it is removed.
"""
import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from coverage_common import (  # noqa: E402
    ROOT, TASK_ID, allowlist, cells, due, milestone, parse_acceptance, reached, tasks, withdrawn,
)

ACCEPTANCE = "docs/ui/ACCEPTANCE.md"
APP = "crates/zookeepr-app"
FIXTURES = "crates/zookeepr-app/tests/ui/fixtures/scenarios"
ALLOW = "ci/ui-coverage-allow.txt"
UNTESTED = ("manual", "bench")
TEST_FN = re.compile(r"\bfn\s+ac_([a-z0-9]+)((?:_\d{2})+)(?![0-9])")
SCENARIO_ID = re.compile(r"`((?:c3|f3|s4|s)-[a-z0-9-]+)`")
TOP_STRING = re.compile(r'([A-Za-z0-9_-]+)\s*=\s*"([^"\\]*)"\s*(?:#.*)?')
TABLE = re.compile(r"\[\[?\s*[A-Za-z0-9_.-]+\s*\]\]?\s*(?:#.*)?")


def fixture_keys(text: str) -> dict[str, str]:
    """The top-level `key = "string"` pairs of a fixture file (`id`, `available`, …), read without tomllib (the CI
    images' Python 3.10 lacks it). Raises ValueError on a malformed table header."""
    keys: dict[str, str] = {}
    depth, top = 0, True
    for n, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if depth:
            depth += line.count("[") - line.count("]")
            continue
        if not line or line.startswith("#"):
            continue
        if line.startswith("["):
            if not TABLE.fullmatch(line):
                raise ValueError(f"line {n}: malformed table header {line!r}")
            top = False
            continue
        m = TOP_STRING.fullmatch(line)
        if m and top:
            keys[m.group(1)] = m.group(2)
        elif "=" in line:
            depth = max(0, line.count("[") - line.count("]"))
    return keys


def scenarios(text: str) -> dict[str, tuple[int | None, bool]]:
    """ACCEPTANCE §Scenarios: id → (Avail. milestone or None for `—`, is a mockup scenario)."""
    out: dict[str, tuple[int | None, bool]] = {}
    heading, col = "", None
    for line in text.splitlines():
        if line.startswith("## Criteria"):
            break
        if line.startswith("#"):
            heading, col = line, None
        elif line.startswith("| Scenario"):
            header = cells(line)
            col = header.index("Avail.") if "Avail." in header else None
        elif line.startswith("| `") and col is not None:
            c = cells(line)
            out[c[0].strip("`")] = (milestone(c[col]), "Mockup" in heading)
    return out


def at(m: int | None) -> int:
    """A milestone for comparisons: none (`—`) sorts after every real one."""
    return 99 if m is None else m


def primary(verify: str) -> str:
    return re.split(r"[;, (]", verify.strip(), maxsplit=1)[0]


def tested(root: Path) -> dict[str, list[str]]:
    """AC id → the `fn ac_…` tests naming it, as `<file>::<fn>`."""
    out: dict[str, list[str]] = {}
    for path in sorted((root / APP).rglob("*.rs")):
        text = path.read_text(encoding="utf-8")
        for m in TEST_FN.finditer(text):
            for nn in m.group(2).strip("_").split("_"):
                out.setdefault(f"AC-{m.group(1).upper()}-{nn}", []).append(f"{path.relative_to(root).as_posix()}::{m.group(0)[3:]}")
    return out


def lint(root: Path, current: int | None = None) -> tuple[list[str], list[str]]:
    """(problems, allowlisted gaps still open)."""
    problems: list[str] = []
    text = (root / ACCEPTANCE).read_text(encoding="utf-8")
    acs = parse_acceptance(text, {"stmt": 1, "scen": 2, "verify": 3, "src": 4, "ms": 5})
    scen = scenarios(text)
    roadmap = (root / "docs/ROADMAP.md").read_text(encoding="utf-8")
    current = reached(roadmap) if current is None else current
    ticked = tasks(roadmap)
    allowed, problems_allow = allowlist(root / ALLOW)
    problems += [f"allowlist: {p}" for p in problems_allow]
    gaps: set[str] = set()

    tests = tested(root)
    for ac, where in sorted(tests.items()):
        if ac not in acs or withdrawn(acs[ac]):
            state = "withdrawn" if ac in acs else "not in " + ACCEPTANCE
            problems.append(f"unknown: {where[0]} names {ac}, which is {state}")

    live = {a: c for a, c in acs.items() if not withdrawn(c)}
    in_scope = {a for a, c in live.items()
                if due(milestone(c["ms"]), TASK_ID.findall(c.get("src", "")), ticked, current, every=True)}
    for ac in sorted(in_scope):
        if primary(live[ac]["verify"]) not in UNTESTED and ac not in tests:
            gaps.add(ac)

    fixtures = {p.stem: p for p in sorted((root / FIXTURES).glob("*.toml"))}
    needed: set[str] = set()
    for ac, c in sorted(live.items()):
        named = SCENARIO_ID.findall(c["scen"])
        for s in named:
            if s not in scen:
                problems.append(f"scenarios: {ac} names `{s}`, which ACCEPTANCE §Scenarios does not list")
            elif (ac in in_scope and not c["scen"].startswith(("all ", "every "))
                  and due(scen[s][0], TASK_ID.findall(c["src"]), ticked, current, every=True)):
                needed.add(s)
        own = at(milestone(c["ms"]))
        if c["scen"].startswith(("all ", "every ")):
            ok = any(mock and at(av) <= own for s, (av, mock) in scen.items() if s not in named)
        else:
            ok = any(s in scen and at(scen[s][0]) <= own for s in named)
        if not ok:
            problems.append(f"available: {ac} (M{own}) names no scenario available by M{own}: {c['scen']!r}")
    gaps |= needed - set(fixtures)

    for stem, path in fixtures.items():
        rel = path.relative_to(root).as_posix()
        try:
            data = fixture_keys(path.read_text(encoding="utf-8"))
        except ValueError as e:
            problems.append(f"fixtures: {rel}: {e}")
            continue
        if data.get("id") != stem:
            problems.append(f"fixtures: {rel}: id {data.get('id')!r} is not its file name")
        if stem not in scen:
            problems.append(f"fixtures: {rel}: `{stem}` is not in ACCEPTANCE §Scenarios")
        elif milestone(str(data.get("available", ""))) != scen[stem][0]:
            want = f"M{scen[stem][0]}" if scen[stem][0] is not None else "—"
            problems.append(f"fixtures: {rel}: available {data.get('available')!r}, ACCEPTANCE says {want}")

    for gap in sorted(gaps - allowed):
        if gap.startswith("AC-"):
            c = live[gap]
            problems.append(f"tests: {gap} ({c['ms']}, {primary(c['verify'])}) has no `fn {gap.lower().replace('-', '_')}_…` test")
        else:
            problems.append(f"fixtures: `{gap}` (needed at M{current}) has no {FIXTURES}/{gap}.toml")
    for entry in sorted(allowed - gaps):
        problems.append(f"allowlist: {ALLOW}: {entry} is covered or out of scope now; remove its entry")
    return problems, sorted(gaps & allowed)


def report(problems: list[str], open_gaps: list[str], current: int) -> int:
    for p in problems:
        print(f"ui-coverage: {p}", file=sys.stderr)
    if problems:
        print(f"ui-coverage: {len(problems)} problem(s) at M{current}", file=sys.stderr)
        return 1
    print(f"ui-coverage: ok at M{current} ({len(open_gaps)} allowlisted gap(s) in {ALLOW} still open)")
    return 0


FIXTURE = {
    "docs/ROADMAP.md": "- [x] **M1.U0** harness\n- [ ] **M2.U1** tree\n- [ ] **M2.U2** other\n",
    ACCEPTANCE: (
        "## Scenarios\n\n### Mockup scenarios\n\n| Scenario | Mockup | Window | Avail. | State |\n|---|---|---|---|---|\n"
        "| `c3-main` | `layout-c3.html` | 1280×800 | M1 | base |\n| `c3-filter` | `layout-c3.html` | 1280×800 | M2 | f |\n"
        "\n### Extra scenarios\n\n| Scenario | Base | Avail. | Delta |\n|---|---|---|---|\n"
        "| `s-gate-grid` | — | M0 | grid |\n| `s-hover-row` | `c3-main` | M1 | hover |\n"
        "\n## Criteria\n\n| ID | Statement | Scenario | Verify | Source | Milestone |\n|---|---|---|---|---|---|\n"
        "| AC-TOK-01 | tokens | `c3-main` | probe | D1 | M1 |\n"
        "| AC-TOK-02 | gate | `s-gate-grid` | unit | D1 | M1 |\n"
        "| AC-RAIL-01 | rail | all mockup scenarios except `c3-filter` | scan | D1 | M1 |\n"
        "| AC-TREE-01 | later | `c3-filter` | interact | D1 | M2 |\n"
        "| AC-TREE-02 | task | `c3-main` | interact | D1, M2.U1 | M2 |\n"
        "| AC-TERM-11 | by hand | `c3-main` | manual | D1 | M1 |\n"
        "| AC-TERM-12 | hover | `s-hover-row` | interact | D1 | M1 |\n"
        "| AC-TRAY-22 | Withdrawn (scope review). | — | — | — | — |\n"
    ),
    f"{APP}/tests/ui/tok.rs": "#[test]\nfn ac_tok_01_02_tokens() {}\nfn helper_ac_tok_09() {}\n",
    f"{APP}/src/vm/rail.rs": "#[test]\nfn ac_rail_01_scan() {}\n",
    f"{APP}/tests/ui/term.rs": "#[test]\nfn ac_term_12_hover() {}\n",
    f"{FIXTURES}/c3-main.toml": 'id = "c3-main"\navailable = "M1"\n',
    f"{FIXTURES}/s-gate-grid.toml": 'id = "s-gate-grid"\navailable = "M0"\n',
    ALLOW: "# shrink-only\ns-hover-row\n",
}


def selftest() -> int:
    failures = []

    def run(edits: dict[str, tuple[str, str] | None], expect: str | None, current: int | None = None,
            absent: str | None = None) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for rel, text in FIXTURE.items():
                if rel in edits:
                    if edits[rel] is None:
                        continue
                    old, new = edits[rel]
                    if old not in text:
                        failures.append(f"fixture edit {old!r} does not apply to {rel}")
                    text = text.replace(old, new)
                (root / rel).parent.mkdir(parents=True, exist_ok=True)
                (root / rel).write_text(text, encoding="utf-8")
            problems, _ = lint(root, current)
        if expect is None and problems:
            failures.append(f"a clean tree reported {problems}")
        elif expect is not None and not any(p.startswith(expect) for p in problems):
            failures.append(f"{expect!r} was not reported (got {problems})")
        if absent is not None and any(p.startswith(absent) for p in problems):
            failures.append(f"{absent!r} was reported before it is due (got {problems})")

    tok = f"{APP}/tests/ui/tok.rs"
    run({}, None)
    run({tok: ("fn ac_tok_01_02_tokens", "fn ac_tok_01_tokens")}, "tests: AC-TOK-02 (M1, unit)")
    run({f"{APP}/src/vm/rail.rs": None}, "tests: AC-RAIL-01")
    roadmap = "docs/ROADMAP.md"
    run({}, None, current=2)  # M2 in progress, M2.U1 unticked: neither its criterion nor the ref-less one is due
    run({roadmap: ("- [ ] **M2.U1**", "- [x] **M2.U1**")}, "tests: AC-TREE-02 (M2, interact)", absent="tests: AC-TREE-01")
    run({roadmap: ("- [ ] **M2.U1** tree\n- [ ] **M2.U2**", "- [x] **M2.U1** tree\n- [x] **M2.U2**")}, "tests: AC-TREE-01")
    run({}, "tests: AC-TREE-01", current=3)
    run({}, "tests: AC-TREE-02", current=3)
    run({tok: ("fn ac_tok_01_02_tokens", "fn ac_tok_01_02_03_tokens")}, "unknown: crates/zookeepr-app/tests/ui/tok.rs::ac_tok_01_02_03")
    run({tok: ("fn helper_ac_tok_09", "fn ac_tray_22_gone")}, "unknown: crates/zookeepr-app/tests/ui/tok.rs::ac_tray_22 names AC-TRAY-22, which is withdrawn")
    run({ACCEPTANCE: ("| hover | `s-hover-row` |", "| hover | `s-hover-row`, `s-no-such` |")}, "scenarios: AC-TERM-12 names `s-no-such`")
    run({f"{FIXTURES}/c3-main.toml": None}, "fixtures: `c3-main` (needed at M1)")
    run({f"{FIXTURES}/c3-main.toml": ('available = "M1"', 'available = "M2"')}, f"fixtures: {FIXTURES}/c3-main.toml: available 'M2'")
    run({f"{FIXTURES}/c3-main.toml": ('id = "c3-main"', 'id = "c3-other"')}, f"fixtures: {FIXTURES}/c3-main.toml: id 'c3-other'")
    run({f"{FIXTURES}/s-gate-grid.toml": ('available = "M0"', 'available = "M0"\n[')}, f"fixtures: {FIXTURES}/s-gate-grid.toml:")
    run({ACCEPTANCE: ("| `s-hover-row` | `c3-main` | M1 |", "| `s-hover-row` | `c3-main` | M3 |")}, "available: AC-TERM-12 (M1)")
    run({ACCEPTANCE: ("all mockup scenarios except `c3-filter`", "all mockup scenarios except `c3-main`, `c3-filter`")},
        "available: AC-RAIL-01 (M1)")
    run({ALLOW: ("s-hover-row\n", "s-hover-row\nAC-TOK-01\n")}, f"allowlist: {ALLOW}: AC-TOK-01 is covered")
    run({ALLOW: ("s-hover-row\n", "s-hover-row\ns-hover-row\n")}, "allowlist: ui-coverage-allow.txt:3: s-hover-row listed twice")
    run({ALLOW: ("s-hover-row\n", "")}, "fixtures: `s-hover-row` (needed at M1)")
    for f in failures:
        print(f"ui-coverage: selftest: {f}", file=sys.stderr)
    if failures:
        return 1
    print("ui-coverage: selftest ok")
    return 0


def main(argv: list[str]) -> int:
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")  # messages quote § and — (Windows consoles: cp1252)
    if "--selftest" in argv:
        return selftest()
    current = milestone(argv[argv.index("--milestone") + 1]) if "--milestone" in argv else None
    problems, open_gaps = lint(ROOT, current)
    roadmap = (ROOT / "docs/ROADMAP.md").read_text(encoding="utf-8")
    return report(problems, open_gaps, reached(roadmap) if current is None else current)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
