#!/usr/bin/env python3
"""`report` job of e2e-nightly.yml (ROADMAP M2.B1, testing/E2E.md §5.1, §5.6): merges the JUnit reports of every run
into e2e-report.md.

  python3 ci/e2e-report.py report <junit-dir> <out-dir>   reads every <junit-dir>/**/<label>.xml (ci/nightly-run.sh)
                                                          and NEEDS (the `needs` context as JSON); writes
                                                          <out-dir>/e2e-report.md and <out-dir>/e2e-results.json
  python3 ci/e2e-report.py issues <out-dir>               opens or updates a `flaky` issue per flake (`gh`)
  python3 ci/e2e-report.py --selftest

The report: the job results; per run its counts; every failure with its test name; per journey its result in every run;
per criterion (the ACs its tests cite, ci/e2e_acs.py) pass / fail / not run, where a criterion whose only tests are
quarantined is `fail` (E2E.md §5.6); the criteria no run covered; flakes (a test of `flake-hunt` that failed on some
seeds and passed on others); and the quarantined runs.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

import e2e_acs

ROOT = Path(__file__).resolve().parent.parent
QUARANTINED = "-quarantined"
FLAKE_HUNT = re.compile(r"^flake-hunt-(\d+)$")


def parse_junit(path: Path) -> dict:
    """{"<binary>::<test>": (status, message)} of one nextest JUnit file; status is pass, fail or skip."""
    out = {}
    for case in ET.parse(path).getroot().iter("testcase"):
        cls = case.get("classname", "")
        binary = cls.split("::", 1)[1] if "::" in cls else cls
        status, message = "pass", ""
        for child in case:
            if child.tag in ("failure", "error"):
                status = "fail"
                message = first_line(child.get("message") or "", child.text or "")
                break
            if child.tag == "skipped":
                status = "skip"
        out[f"{binary}::{case.get('name', '')}"] = (status, message)
    return out


def first_line(message: str, text: str) -> str:
    """The panic message (the line after `panicked at …`) when the output has one, else the first line."""
    lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
    for i, ln in enumerate(lines[:-1]):
        if "panicked at" in ln:
            return lines[i + 1]
    first = (message or text).strip().splitlines()
    return first[0] if first else ""


def load_runs(junit_dir: Path) -> dict:
    runs = {}
    for p in sorted(junit_dir.rglob("*.xml")):
        runs.setdefault(p.stem, {}).update(parse_junit(p))
    return runs


def flakes(runs: dict) -> list[dict]:
    seeds: dict[str, dict[str, list[int]]] = {}
    for label, results in runs.items():
        m = FLAKE_HUNT.match(label)
        if not m:
            continue
        for test, (status, _) in results.items():
            if status in ("pass", "fail"):
                seeds.setdefault(test, {"pass": [], "fail": []})[status].append(int(m.group(1)))
    return [
        {"test": t, "failed_seeds": sorted(s["fail"]), "passed_seeds": sorted(s["pass"])}
        for t, s in sorted(seeds.items())
        if s["fail"] and s["pass"]
    ]


def ac_results(runs: dict, cites: dict) -> tuple[dict, list[str]]:
    """({AC: (result, gating passes, gating failures, quarantined-only tests)}, ACs no run covered)."""
    by_key: dict[str, dict[str, list[str]]] = {}
    for label, results in runs.items():
        kind = "quarantined" if label.endswith(QUARANTINED) else "gating"
        for test, (status, _) in results.items():
            if status == "skip":
                continue
            binary, _, name = test.partition("::")
            by_key.setdefault(e2e_acs.key_of(binary, name), {"gating": [], "quarantined": []})[kind].append(status)
    acs: dict[str, dict[str, list[str]]] = {}
    for key, ids in cites.items():
        for ac in ids:
            slot = acs.setdefault(ac, {"gating": [], "quarantined": []})
            ran = by_key.get(key)
            if ran:
                slot["gating"] += ran["gating"]
                slot["quarantined"] += ran["quarantined"]
    table, uncovered = {}, []
    for ac in sorted(acs, key=sort_key):
        g, q = acs[ac]["gating"], acs[ac]["quarantined"]
        if not g and not q:
            uncovered.append(ac)
            continue
        if "fail" in g or not g:
            result = "fail"
        else:
            result = "pass"
        table[ac] = (result, g.count("pass"), g.count("fail"), len(q))
    return table, uncovered


def sort_key(ac: str):
    m = re.match(r"AC-([A-Z]+)-(\d+)(.*)", ac)
    return (m.group(1), int(m.group(2)), m.group(3)) if m else (ac, 0, "")


def render(runs: dict, needs: dict, cites: dict, journeys: dict, meta: dict) -> tuple[str, dict]:
    jobs_red = sorted(j for j, v in needs.items() if v.get("result") != "success")
    failures = [
        (label, test, msg)
        for label, results in sorted(runs.items())
        if not label.endswith(QUARANTINED)
        for test, (status, msg) in sorted(results.items())
        if status == "fail"
    ]
    verdict = "green" if not jobs_red and not failures else "red"
    lines = [f"# e2e-nightly report: **{verdict}**", ""]
    if meta:
        lines += [f"Commit `{meta.get('sha', '?')}` on `{meta.get('ref', '?')}`, run {meta.get('run', '?')}.", ""]

    lines += ["## Jobs", "", "| Job | Result |", "|---|---|"]
    lines += [f"| {j} | {v.get('result')} |" for j, v in sorted(needs.items())]

    lines += ["", "## Runs", "", "| Run | Tests | Passed | Failed | Skipped |", "|---|---|---|---|---|"]
    for label, results in sorted(runs.items()):
        st = [s for s, _ in results.values()]
        lines.append(f"| {label} | {len(st)} | {st.count('pass')} | {st.count('fail')} | {st.count('skip')} |")

    lines += ["", "## Failures", ""]
    if failures:
        lines += ["| Run | Test | Message |", "|---|---|---|"]
        lines += [f"| {label} | `{test}` | {cell(msg)} |" for label, test, msg in failures]
    else:
        lines.append("None.")

    lines += ["", "## Journeys", "", "| Journey | Test | Tier | Passed in | Failed in |", "|---|---|---|---|---|"]
    for key, (jid, tier, _) in sorted(journeys.items(), key=lambda kv: (kv[1][0], kv[0])):
        passed, failed = [], []
        for label, results in sorted(runs.items()):
            for test, (status, _) in results.items():
                b, _, n = test.partition("::")
                if e2e_acs.key_of(b, n) == key:
                    (passed if status == "pass" else failed if status == "fail" else []).append(label)
        lines.append(f"| {jid} | `{key.split('::', 1)[1]}` | {tier} | {', '.join(passed) or '—'} | {', '.join(failed) or '—'} |")

    table, uncovered = ac_results(runs, cites)
    lines += ["", "## Criteria", "", "| AC | Result | Gating passes | Gating failures | Quarantined runs |",
              "|---|---|---|---|---|"]
    lines += [f"| {ac} | {r} | {p} | {f} | {q} |" for ac, (r, p, f, q) in table.items()]

    lines += ["", "## Criteria no run covered", ""]
    lines.append(", ".join(uncovered) if uncovered else "None.")

    found = flakes(runs)
    lines += ["", "## Flakes (flake-hunt)", ""]
    if found:
        lines += ["| Test | Failed on seeds | Passed on seeds |", "|---|---|---|"]
        lines += [f"| `{f['test']}` | {f['failed_seeds']} | {f['passed_seeds']} |" for f in found]
    else:
        lines.append("None.")

    lines += ["", "## Quarantined runs (non-gating)", ""]
    q = [(label, test, s) for label, results in sorted(runs.items()) if label.endswith(QUARANTINED)
         for test, (s, _) in sorted(results.items())]
    lines += [f"- {label}: `{test}` {s}" for label, test, s in q] or ["None."]

    results = {
        "verdict": verdict,
        "meta": meta,
        "jobs": {j: v.get("result") for j, v in needs.items()},
        "runs": {label: {t: s for t, (s, _) in r.items()} for label, r in runs.items()},
        "flakes": found,
    }
    return "\n".join(lines) + "\n", results


def cell(text: str) -> str:
    return text.replace("|", "\\|")[:200]


def main_report(junit_dir: str, out_dir: str) -> int:
    needs = json.loads(os.environ.get("NEEDS") or "{}")
    meta = {k: os.environ.get(v, "") for k, v in (("sha", "GITHUB_SHA"), ("ref", "GITHUB_REF_NAME"), ("run", "GITHUB_RUN_ID"))}
    cites, journeys = e2e_acs.scan(ROOT)
    md, results = render(load_runs(Path(junit_dir)), needs, cites, journeys, meta)
    out = Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    (out / "e2e-report.md").write_text(md)
    (out / "e2e-results.json").write_text(json.dumps(results, indent=1, sort_keys=True))
    print(f"e2e-report: {results['verdict']}, {len(results['flakes'])} flake(s)")
    return 0


def gh(*args: str) -> str:
    return subprocess.run(["gh", *args], check=True, capture_output=True, text=True).stdout


def main_issues(out_dir: str) -> int:
    results = json.loads((Path(out_dir) / "e2e-results.json").read_text())
    if not results["flakes"]:
        print("e2e-report: no flake")
        return 0
    server, repo, run = (os.environ.get(k, "") for k in ("GITHUB_SERVER_URL", "GITHUB_REPOSITORY", "GITHUB_RUN_ID"))
    link = f"{server}/{repo}/actions/runs/{run}"
    gh("label", "create", "flaky", "--force", "--color", "d93f0b", "--description", "fails on some seeds (flake-hunt)")
    for f in results["flakes"]:
        title = f"flaky: {f['test']}"
        body = (f"`flake-hunt` in {link}: failed on seeds {f['failed_seeds']}, passed on seeds {f['passed_seeds']}.\n"
                f"Reproduce: `just e2e <id> --seed <s> --repeat 20` (testing/E2E.md §5.6); artefacts: the run's "
                f"`e2e-artifacts-flake-hunt-<seed>` uploads.")
        found = json.loads(gh("issue", "list", "--label", "flaky", "--state", "open", "--search", f"in:title \"{title}\"",
                              "--json", "number,title"))
        number = next((i["number"] for i in found if i["title"] == title), None)
        if number:
            gh("issue", "comment", str(number), "--body", body)
        else:
            gh("issue", "create", "--title", title, "--label", "flaky", "--body", body)
        print(f"e2e-report: {title} ({'updated #' + str(number) if number else 'opened'})")
    return 0


def selftest() -> int:
    failures = []

    def junit(cases: list[tuple[str, str, str]]) -> str:
        body = "".join(
            f'<testcase name="{n}" classname="{c}">' + ("<failure message=\"boom\">x</failure>" if s == "fail"
                                                     else "<skipped/>" if s == "skip" else "") + "</testcase>"
            for c, n, s in cases
        )
        return f'<?xml version="1.0"?><testsuites><testsuite name="s">{body}</testsuite></testsuites>'

    with tempfile.TemporaryDirectory() as d:
        root = Path(d)
        (root / "junit-a").mkdir()
        (root / "junit-b").mkdir()
        j = "zookeepr-testkit::e2e_journeys"
        (root / "junit-a/flake-hunt-1.xml").write_text(junit([(j, "e2e_04::e2e_04_crash", "fail"), (j, "e2e_11::e2e_11_x", "pass")]))
        (root / "junit-a/flake-hunt-2.xml").write_text(junit([(j, "e2e_04::e2e_04_crash", "pass"), (j, "e2e_11::e2e_11_x", "pass")]))
        (root / "junit-b/int-linux-full-1.xml").write_text(junit([("zookeepr::git_status", "a", "pass"),
                                                                 ("zookeepr::git_status", "b", "skip")]))
        (root / "junit-b/int-linux-full-1-quarantined.xml").write_text(junit([("zookeepr::serve_lock", "q", "pass")]))
        runs = load_runs(root)
        if runs["flake-hunt-1"]["e2e_journeys::e2e_04::e2e_04_crash"] != ("fail", "boom"):
            failures.append(f"parse: {runs['flake-hunt-1']}")
        if runs["int-linux-full-1"]["git_status::b"][0] != "skip":
            failures.append("skipped case")
        if first_line("thread 'a' panicked at", "out\nthread 'a' panicked at f.rs:1:2:\n  boom: 3\n") != "boom: 3":
            failures.append("first_line misses the panic message")
        if first_line("", "only line\nmore") != "only line" or first_line("", "") != "":
            failures.append("first_line without a panic")
        if flakes(runs) != [{"test": "e2e_journeys::e2e_04::e2e_04_crash", "failed_seeds": [1], "passed_seeds": [2]}]:
            failures.append(f"flakes: {flakes(runs)}")
        cites = {
            "e2e_journeys::e2e_04_crash": {"AC-CORE-6"},
            "e2e_journeys::e2e_11_x": {"AC-CLI-5"},
            "git_status::a": {"AC-GIT-10"},
            "git_status::b": {"AC-GIT-11"},
            "serve_lock::q": {"AC-CORE-9"},
        }
        table, uncovered = ac_results(runs, cites)
        want = {"AC-CORE-6": ("fail", 1, 1, 0), "AC-CLI-5": ("pass", 2, 0, 0), "AC-GIT-10": ("pass", 1, 0, 0),
                "AC-CORE-9": ("fail", 0, 0, 1)}
        if table != want or uncovered != ["AC-GIT-11"]:
            failures.append(f"acs: {table} / {uncovered}")
        journeys = {"e2e_journeys::e2e_04_crash": ("E2E-04", "fast", "linux")}
        md, res = render(runs, {"x": {"result": "success"}}, cites, journeys, {})
        if res["verdict"] != "red" or "| flake-hunt-1 | `e2e_journeys::e2e_04::e2e_04_crash` | boom |" not in md:
            failures.append(f"render failures:\n{md}")
        if "| E2E-04 | `e2e_04_crash` | fast | flake-hunt-2 | flake-hunt-1 |" not in md:
            failures.append(f"render journeys:\n{md}")
        green, res = render({"r": {"git_status::a": ("pass", "")}}, {"x": {"result": "success"}}, cites, {}, {})
        if res["verdict"] != "green":
            failures.append("a clean run is not green")
        _, res = render({}, {"x": {"result": "failure"}}, cites, {}, {})
        if res["verdict"] != "red":
            failures.append("a red job is not red")
    for f in failures:
        print(f"e2e-report selftest: FAIL: {f}", file=sys.stderr)
    print("e2e-report selftest: " + ("FAIL" if failures else "ok"))
    return 1 if failures else 0


def main() -> int:
    args = sys.argv[1:]
    if args == ["--selftest"]:
        return selftest()
    if len(args) == 3 and args[0] == "report":
        return main_report(args[1], args[2])
    if len(args) == 2 and args[0] == "issues":
        return main_issues(args[1])
    print(__doc__, file=sys.stderr)
    return 64


if __name__ == "__main__":
    sys.exit(main())
