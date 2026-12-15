#!/usr/bin/env python3
"""`flake-review` of test-weekly.yml (ROADMAP M2.B1, testing/E2E.md §5.6): flake-report.md, read by the user on Mondays.

  python3 ci/flake-review.py <out-dir>    needs `gh` with GH_TOKEN and GITHUB_REPOSITORY
  python3 ci/flake-review.py --selftest

Over the last 7 days: per-test failure rates from the `e2e-results.json` of every e2e-nightly.yml run on `main`
(artifact `e2e-report`, ci/e2e-report.py), per-job failure rates of the ci.yml runs on `main`, the `flaky` issues opened,
and every quarantine entry (crates/zookeepr-testkit/QUARANTINE.toml) with its days left. Each entry ends in fix,
delete the test, or one extension of at most 14 days with the user's approval (a second one is not allowed).
"""
import datetime as dt
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import quarantine

DAYS = 7


def gh(*args: str) -> str:
    return subprocess.run(["gh", *args], check=True, capture_output=True, text=True).stdout


def gh_api(path: str) -> dict:
    return json.loads(gh("api", "-H", "Accept: application/vnd.github+json", path))


def test_rates(results: list[dict]) -> list[tuple[str, int, int]]:
    """(test, failed runs, runs) over the gating runs of the nightlies, failing tests first."""
    seen: dict[str, list[int]] = {}
    for res in results:
        per_test: dict[str, set] = {}
        for label, tests in res.get("runs", {}).items():
            if label.endswith("-quarantined"):
                continue
            for test, status in tests.items():
                if status in ("pass", "fail"):
                    per_test.setdefault(test, set()).add(status)
        for test, statuses in per_test.items():
            slot = seen.setdefault(test, [0, 0])
            slot[0] += "fail" in statuses
            slot[1] += 1
    rows = [(t, f, n) for t, (f, n) in seen.items()]
    return sorted(rows, key=lambda r: (-r[1] / r[2], r[0]))


def job_rates(runs_jobs: list[list[dict]]) -> list[tuple[str, int, int]]:
    """(job, failed, finished) over the ci.yml runs (each a list of `{name, conclusion}`), failing jobs first."""
    seen: dict[str, list[int]] = {}
    for jobs in runs_jobs:
        for job in jobs:
            if job.get("conclusion") in ("success", "failure"):
                slot = seen.setdefault(job["name"], [0, 0])
                slot[0] += job["conclusion"] == "failure"
                slot[1] += 1
    return sorted(((j, f, n) for j, (f, n) in seen.items()), key=lambda r: (-r[1] / r[2], r[0]))


def render(today: dt.date, nightlies: int, tests: list, ci_runs: int, jobs: list, issues: list, entries: list) -> str:
    lines = [f"# Flake review, week ending {today}", "",
             f"{nightlies} e2e-nightly run(s) and {ci_runs} ci.yml run(s) on `main` in the last {DAYS} days.", ""]
    failing = [r for r in tests if r[1]]
    lines += ["## Tests that failed in a nightly", ""]
    if failing:
        lines += ["| Test | Failed | Runs | Rate |", "|---|---|---|---|"]
        lines += [f"| `{t}` | {f} | {n} | {100 * f / n:.0f} % |" for t, f, n in failing]
    else:
        lines.append(f"None ({len(tests)} tests ran).")
    lines += ["", "## ci.yml jobs on `main`", ""]
    if jobs:
        lines += ["| Job | Failed | Runs | Rate |", "|---|---|---|---|"]
        lines += [f"| {j} | {f} | {n} | {100 * f / n:.0f} % |" for j, f, n in jobs]
    else:
        lines.append("No finished run.")
    lines += ["", "## `flaky` issues opened", ""]
    lines += [f"- [#{i['number']}]({i['url']}) {i['title']} ({i['state'].lower()})" for i in issues] or ["None."]
    lines += ["", "## Quarantine", ""]
    if entries:
        lines += ["| Test | Issue | Expires | Days left | Decision |", "|---|---|---|---|---|"]
        for e in entries:
            left = (e["expires"] - today).days if isinstance(e.get("expires"), dt.date) else "?"
            lines.append(f"| `{e.get('test')}` | {e.get('issue')} | {e.get('expires')} | {left} | fix, delete, or extend once |")
    else:
        lines.append("No quarantined test.")
    return "\n".join(lines) + "\n"


def collect(repo: str, since: dt.date, work: Path) -> tuple[list, list, list]:
    nightly = gh_api(f"repos/{repo}/actions/workflows/e2e-nightly.yml/runs?branch=main&status=completed"
                     f"&created=>={since}&per_page=100")["workflow_runs"]
    results = []
    for run in nightly:
        dest = work / str(run["id"])
        r = subprocess.run(["gh", "run", "download", str(run["id"]), "-R", repo, "-n", "e2e-report", "-D", str(dest)],
                           capture_output=True, text=True)
        if r.returncode == 0 and (dest / "e2e-results.json").exists():
            results.append(json.loads((dest / "e2e-results.json").read_text()))
        else:
            print(f"flake-review: run {run['id']} has no e2e-report ({r.stderr.strip()})", file=sys.stderr)
    ci = gh_api(f"repos/{repo}/actions/workflows/ci.yml/runs?branch=main&status=completed&created=>={since}"
                f"&per_page=100")["workflow_runs"]
    ci_jobs = [gh_api(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"] for run in ci]
    issues = json.loads(gh("issue", "list", "-R", repo, "--label", "flaky", "--state", "all", "--search",
                           f"created:>={since}", "--json", "number,title,url,state"))
    return results, ci_jobs, issues


def main_review(out_dir: str) -> int:
    repo = os.environ["GITHUB_REPOSITORY"]
    today = dt.date.today()
    with tempfile.TemporaryDirectory() as d:
        results, ci_jobs, issues = collect(repo, today - dt.timedelta(days=DAYS), Path(d))
    md = render(today, len(results), test_rates(results), len(ci_jobs), job_rates(ci_jobs), issues,
                quarantine.load(quarantine.ROOT))
    out = Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    (out / "flake-report.md").write_text(md)
    print(md)
    return 0


def selftest() -> int:
    failures = []
    nights = [
        {"runs": {"e2e-linux-full-1": {"a::x": "pass", "a::y": "fail"}, "flake-hunt-1": {"a::y": "pass"},
                  "e2e-linux-full-1-quarantined": {"a::q": "fail"}}},
        {"runs": {"e2e-linux-full-1": {"a::x": "pass", "a::y": "pass", "a::s": "skip"}}},
    ]
    if test_rates(nights) != [("a::y", 1, 2), ("a::x", 0, 2)]:
        failures.append(f"test_rates: {test_rates(nights)}")
    jobs = [[{"name": "e2e-linux (1)", "conclusion": "failure"}, {"name": "linux", "conclusion": "success"}],
            [{"name": "e2e-linux (1)", "conclusion": "success"}, {"name": "mutants-pr", "conclusion": "skipped"}]]
    if job_rates(jobs) != [("e2e-linux (1)", 1, 2), ("linux", 0, 1)]:
        failures.append(f"job_rates: {job_rates(jobs)}")
    today = dt.date(2027, 1, 18)
    entry = {"test": "a::y", "issue": "https://github.com/o/r/issues/4", "expires": dt.date(2027, 1, 24)}
    md = render(today, 2, test_rates(nights), 2, job_rates(jobs), [], [entry])
    for want in ("| `a::y` | 1 | 2 | 50 % |", "| e2e-linux (1) | 1 | 2 | 50 % |", "| 2027-01-24 | 6 |"):
        if want not in md:
            failures.append(f"render lacks {want!r}:\n{md}")
    for f in failures:
        print(f"flake-review selftest: FAIL: {f}", file=sys.stderr)
    print("flake-review selftest: " + ("FAIL" if failures else "ok"))
    return 1 if failures else 0


def main() -> int:
    args = sys.argv[1:]
    if args == ["--selftest"]:
        return selftest()
    if len(args) == 1 and not args[0].startswith("-"):
        return main_review(args[0])
    print(__doc__, file=sys.stderr)
    return 64


if __name__ == "__main__":
    sys.exit(main())
