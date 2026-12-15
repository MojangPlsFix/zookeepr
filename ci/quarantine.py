#!/usr/bin/env python3
"""The int + e2e quarantine policy (ROADMAP M2.B1, testing/E2E.md §5.6) over crates/zookeepr-testkit/QUARANTINE.toml.

  python3 ci/quarantine.py check [--archive A | --list L]  the policy rules (the `test-policy` job); with entries, the
                                                           2 % cap and "the test exists" need the test list: L is
                                                           `cargo nextest list --message-format json` output, A an
                                                           archive of ci/nextest-archive.sh to list
  python3 ci/quarantine.py has-entries                     prints `entries=<n>` (a GitHub step output)
  python3 ci/quarantine.py expr                            prints the nextest filterset of the quarantined tests (empty
                                                           without entries); ci/nightly-run.sh splits the runs with it
  python3 ci/quarantine.py --selftest                      every rule fails on a seeded violation

Rules (each violation prints `quarantine: <rule>: <message>`):
  schema         every entry has `test` (`<binary>::<test>`), `suite`, `acs` (list), `reason`, `owner`, `issue`,
                 `added`, `expires` (dates) and `approved_by`
  issue-link     `issue` is https://github.com/<this repository>/issues/<n>
  expiry         `expires` is at most 14 days after `added` and not before today
  approved       `approved_by = "user"` (only the user approves; agents never edit the file)
  never          no entry covers a never-quarantinable criterion, counting its `acs` and the ACs its test cites
  exists         the test is an int or e2e test of the test list
  cap            at most 2 % of the int + e2e tests are quarantined
"""
import datetime as dt
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

import e2e_acs

ROOT = Path(__file__).resolve().parent.parent
FILE = "crates/zookeepr-testkit/QUARANTINE.toml"
MAX_DAYS = 14
CAP = 0.02
NEVER = {"AC-ENV-11", "AC-ENV-19", "AC-CLI-05", "AC-SEC-07", "AC-PERSIST-14", "AC-PERSIST-26", "AC-RESUME-13",
         "AC-RESUME-24", "AC-CORE-31", "AC-UPG-09"}
TEXT_KEYS = ("test", "suite", "reason", "owner", "issue", "approved_by")
# The int + e2e selection of `just test-int` and `just e2e` (binary level).
INT_OR_E2E = "kind(test) & !binary(/^fast_/) & !binary(/^ui$/)"


def never(ac: str) -> bool:
    return ac.startswith("AC-SEC-") or ac in NEVER


def repo_slug(root: Path) -> str:
    if os.environ.get("GITHUB_REPOSITORY"):
        return os.environ["GITHUB_REPOSITORY"]
    r = subprocess.run(["git", "remote", "get-url", "origin"], capture_output=True, text=True, cwd=root)
    m = re.search(r"github\.com[:/]([^/]+/[^/]+?)(?:\.git)?$", r.stdout.strip())
    return m.group(1) if m else ""


def load(root: Path) -> list[dict]:
    path = root / FILE
    if not path.exists():
        return []
    entries = tomllib.loads(path.read_text()).get("quarantine", [])
    return entries if isinstance(entries, list) else [entries]


def int_e2e_tests(listing: dict) -> set[str]:
    """`<binary>::<test>` of every int and e2e test in `cargo nextest list --message-format json` output."""
    out = set()
    for suite in listing.get("rust-suites", {}).values():
        name, kind = suite.get("binary-name", ""), suite.get("kind", "")
        if kind != "test" or name.startswith("fast_") or name == "ui":
            continue
        out.update(f"{name}::{t}" for t in suite.get("testcases", {}))
    return out


def check(entries: list[dict], today: dt.date, slug: str, cites: dict, tests: set[str] | None) -> list[str]:
    problems = []
    issue = re.compile(rf"https://github\.com/{re.escape(slug)}/issues/\d+") if slug else None
    for i, e in enumerate(entries, 1):
        where = f"{FILE} entry {i} ({e.get('test', '?')})"
        missing = [k for k in TEXT_KEYS if not isinstance(e.get(k), str) or not e[k].strip()]
        if not isinstance(e.get("acs"), list) or not all(isinstance(a, str) for a in e["acs"]):
            missing.append("acs")
        added, expires = e.get("added"), e.get("expires")
        for k, v in (("added", added), ("expires", expires)):
            if not isinstance(v, dt.date) or isinstance(v, dt.datetime):
                missing.append(f"{k} (a date)")
        if missing:
            problems.append(f"schema: {where}: missing or wrong {', '.join(missing)}")
        if isinstance(e.get("test"), str) and "::" not in e["test"]:
            problems.append(f"schema: {where}: `test` must be the nextest id <binary>::<test>")
        if isinstance(e.get("issue"), str) and not (issue and issue.fullmatch(e["issue"])):
            problems.append(f"issue-link: {where}: {e['issue']!r} is not an issue URL of github.com/{slug or '<unknown>'}")
        if isinstance(added, dt.date) and isinstance(expires, dt.date):
            if expires > added + dt.timedelta(days=MAX_DAYS):
                problems.append(f"expiry: {where}: expires {expires} is more than {MAX_DAYS} days after added {added}")
            if expires < today:
                problems.append(f"expiry: {where}: expired on {expires}")
        if e.get("approved_by") != "user":
            problems.append(f"approved: {where}: approved_by must be \"user\", found {e.get('approved_by')!r}")
        test = e.get("test") if isinstance(e.get("test"), str) else ""
        binary, _, name = test.partition("::")
        acs = set(e.get("acs") or []) | cites.get(e2e_acs.key_of(binary, name), set())
        bad = sorted(a for a in acs if isinstance(a, str) and never(a))
        if bad:
            problems.append(f"never: {where}: covers never-quarantinable {', '.join(bad)}")
        if tests is not None and test and test not in tests:
            problems.append(f"exists: {where}: no int or e2e test {test} in the test list")
    if tests is not None and entries:
        limit = int(len(tests) * CAP)
        if len(entries) > limit:
            problems.append(f"cap: {len(entries)} quarantined of {len(tests)} int + e2e tests, the 2 % cap allows {limit}")
    return problems


def expr(entries: list[dict]) -> str:
    """Nextest filterset matching exactly the quarantined tests (`` without entries)."""
    parts = []
    for e in entries:
        binary, _, name = str(e.get("test", "")).partition("::")
        parts.append(f"(binary(={binary}) & test(={name}))")
    return " | ".join(parts)


def nextest_list(archive: str) -> dict:
    r = subprocess.run(
        ["cargo", "nextest", "list", "--archive-file", archive, "--workspace-remap", ".", "--message-format", "json",
         "-E", INT_OR_E2E],
        capture_output=True, text=True, cwd=ROOT,
    )
    if r.returncode != 0:
        print(r.stderr, file=sys.stderr)
        sys.exit(f"quarantine: cargo nextest list failed ({r.returncode})")
    return json.loads(r.stdout)


def main_check(args: list[str]) -> int:
    entries = load(ROOT)
    tests = None
    if entries and args[:1] == ["--list"] and len(args) == 2:
        tests = int_e2e_tests(json.loads(Path(args[1]).read_text()))
    elif entries and args[:1] == ["--archive"] and len(args) == 2:
        tests = int_e2e_tests(nextest_list(args[1]))
    problems = check(entries, dt.date.today(), repo_slug(ROOT), e2e_acs.scan(ROOT)[0], tests)
    if entries and tests is None:
        problems.append("cap: entries exist, so the cap needs the test list (--archive or --list)")
    for p in problems:
        print(f"quarantine: {p}", file=sys.stderr)
    if problems:
        return 1
    print(f"quarantine: ok ({len(entries)} entries)")
    return 0


def selftest() -> int:
    today = dt.date(2027, 1, 12)
    slug = "o/zookeepr"
    good = {
        "test": "e2e_journeys::e2e_04::e2e_04_crash_restart", "suite": "E2E-04", "acs": ["AC-PROTO-35"],
        "reason": "r", "owner": "o", "issue": "https://github.com/o/zookeepr/issues/1",
        "added": dt.date(2027, 1, 10), "expires": dt.date(2027, 1, 24), "approved_by": "user",
    }
    tests = {f"int_x::t{i}" for i in range(99)} | {good["test"]}
    failures = []
    if p := check([good], today, slug, {}, tests):
        failures.append(f"a valid entry fails: {p}")
    seeded = [
        ("schema", {"reason": ""}, {}),
        ("schema", {"added": "2027-01-10"}, {}),
        ("schema", {"test": "e2e_04_crash_restart"}, {}),
        ("issue-link", {"issue": "https://github.com/other/zookeepr/issues/1"}, {}),
        ("issue-link", {"issue": "https://github.com/o/zookeepr/pull/1"}, {}),
        ("expiry", {"expires": dt.date(2027, 1, 25)}, {}),
        ("expiry", {"added": dt.date(2026, 12, 20), "expires": dt.date(2027, 1, 2)}, {}),
        ("approved", {"approved_by": "agent"}, {}),
        ("never", {"acs": ["AC-SEC-02"]}, {}),
        ("never", {"acs": ["AC-RESUME-24"]}, {}),
        ("never", {}, {"e2e_journeys::e2e_04_crash_restart": {"AC-PERSIST-14"}}),
        ("exists", {"test": "e2e_journeys::gone"}, {}),
    ]
    for rule, change, cites in seeded:
        got = check([{**good, **change}], today, slug, cites, tests)
        if not any(p.startswith(f"{rule}:") for p in got):
            failures.append(f"{rule} misses {change or cites}: {got}")
    two = [good, {**good, "test": "int_x::t1"}]
    if not any(p.startswith("cap:") for p in check(two, today, slug, {}, {good["test"], "int_x::t1"} | {f"int_y::t{i}" for i in range(97)})):
        failures.append("cap misses 2 of 99")
    if any(p.startswith("cap:") for p in check(two, today, slug, {}, tests)):
        failures.append("cap rejects 2 of 100")
    if expr([]) != "" or expr([good]) != "(binary(=e2e_journeys) & test(=e2e_04::e2e_04_crash_restart))":
        failures.append(f"expr: {expr([good])!r}")
    listing = {"rust-suites": {
        "zookeepr::git_status": {"binary-name": "git_status", "kind": "test", "testcases": {"a": {}}},
        "zookeepr::fast_x": {"binary-name": "fast_x", "kind": "test", "testcases": {"b": {}}},
        "zookeepr": {"binary-name": "zookeepr", "kind": "lib", "testcases": {"c": {}}},
    }}
    if int_e2e_tests(listing) != {"git_status::a"}:
        failures.append(f"int_e2e_tests: {int_e2e_tests(listing)}")
    with tempfile.TemporaryDirectory() as d:
        (Path(d) / FILE).parent.mkdir(parents=True)
        (Path(d) / FILE).write_text('[[quarantine]]\ntest = "a::b"\nadded = 2027-01-10\n')
        if load(Path(d))[0]["added"] != dt.date(2027, 1, 10) or load(Path(d) / "none") != []:
            failures.append("load")
    for f in failures:
        print(f"quarantine selftest: FAIL: {f}", file=sys.stderr)
    print("quarantine selftest: " + ("FAIL" if failures else "ok"))
    return 1 if failures else 0


def main() -> int:
    args = sys.argv[1:]
    if args == ["--selftest"]:
        return selftest()
    if args[:1] == ["check"]:
        return main_check(args[1:])
    if args == ["has-entries"]:
        print(f"entries={len(load(ROOT))}")
        return 0
    if args == ["expr"]:
        print(expr(load(ROOT)))
        return 0
    print(__doc__, file=sys.stderr)
    return 64


if __name__ == "__main__":
    sys.exit(main())
