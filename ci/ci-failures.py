#!/usr/bin/env python3
"""Recurring CI failure classes against the rule ledger (AC-BUILD-29; `just ci-failures [N]`, ci-failures.yml).

  python3 ci/ci-failures.py [--runs N] [--workflow ci.yml] [--threshold 2] [--issues]
  python3 ci/ci-failures.py --selftest

Reads the last N runs of the workflow through `gh` (GH_TOKEN in CI). For every failed job it takes the failed steps
and, where a step's name does not say what broke, the job's log: rustfmt diffs, compile errors, failing tests (nextest
`FAIL` lines, else the panicking file), missed mutants, the messages of the repo's checkers. Each failure gets a class
id (`classify`); a class counts once per run, even if several jobs or shards report it. Steps that only repeat other jobs
(`ci-passed`, `ci-draft`, `ci-dispatch`, `every … succeeded`) are skipped. A class seen in `--threshold` or more runs is recurring; it is
covered when a row of docs/RULES.md names it in its Class cell (globs such as `test:*` work) with an Enforcer other
than `—`. A class has stopped once STOPPED_AFTER green runs followed its last failure. The report (markdown, stdout) lists
every class; recurring, uncovered ones that have not stopped are flagged, and with `--issues` each gets an open issue
`recurring CI failure: <class>` (created, or its body replaced with the current evidence). The issue closes when the class
stops or gets an enforcer; one closed by hand stays closed until the class fails again. GitHub's own failures (`infra:*`)
are never flagged.
"""
import fnmatch
import hashlib
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LEDGER = ROOT / "docs/RULES.md"
TITLE = "recurring CI failure: "
STOPPED_AFTER = 15
ISSUE_MARKER = "_Updated by ci-failures.yml (ci/ci-failures.py)._"
# Failed step name → class, whatever the job (the names ci.yml's steps carry).
STEP_CLASSES = {
    "fmt": "rustfmt",
    "file-size": "file-size",
    "ci-lint": "workflow-shape",
    "notices-check": "notices-drift",
    "licenses-check": "licenses",
    "e2e-coverage": "e2e-traceability",
    "ui-coverage": "ui-traceability",
    "ac-ids": "ac-id-duplicate",
    "agent docs": "agent-docs",
    "boundary-checks": "crate-boundary",
    "testkit boundary rule": "crate-boundary",
    "bindings-fresh": "bindings-drift",
    "icons-check": "icons",
    "cargo-deny": "cargo-deny",
    "budget": "job-budget",
    "Initialize containers": "infra:container",
    "Set up job": "infra:runner",
}
# Log line → class, for the steps whose name says only "the tests failed" (first match per line wins).
LOG_CLASSES = [
    (re.compile(r"^Diff in \S+\.rs"), "rustfmt"),
    (re.compile(r"^file-size: \S+: \d+ bytes >"), "file-size"),
    (re.compile(r"^ci-lint: [\w-]+: "), "workflow-shape"),
    (re.compile(r"THIRD-PARTY-NOTICES is stale"), "notices-drift"),
    (re.compile(r"^licenses-check \[herdr-headers\]"), "herdr-notices"),
    (re.compile(r"^licenses-check \["), "licenses"),
    (re.compile(r"^mutants-scope: (?!ok)"), "mutants-scope"),
    (re.compile(r"recipe `mutants-scope-check` failed"), "mutants-scope"),
    (re.compile(r"recipe `mutants-filter-check` failed"), "mutants-filter"),
    (re.compile(r"recipe `mutants-skips-check` failed"), "mutants-skips"),
    (re.compile(r"^e2e-coverage: (?!ok|selftest ok|pending)"), "e2e-traceability"),
    (re.compile(r"^ui-coverage: (?!ok|selftest ok)"), "ui-traceability"),
    (re.compile(r"^ac-ids: .* defined \d+ times"), "ac-id-duplicate"),
    (re.compile(r"^zk-holder-audit: \d+ PTY holders of this run outlived"), "leaked-processes"),
    (re.compile(r"^MISSED\s"), "missed-mutants"),
    (re.compile(r"\*\*FAIL\*\*: \d+ missed mutant"), "missed-mutants"),
    (re.compile(r"recipe `ui-coverage` failed"), "ui-traceability"),
    (re.compile(r"recipe `e2e-coverage` failed"), "e2e-traceability"),
    (re.compile(r"Docker pull failed"), "infra:container"),
    (re.compile(r"Unable to download artifact"), "infra:artifact"),
]
NEXTEST_FAIL = re.compile(r"^\s*(?:FAIL|TIMEOUT|SIGSEGV|SIGABRT|SIGKILL|SIGTERM|LEAK-FAIL)\s+\[[^\]]*\]\s+"
                          r"(?:\(\s*\d+/\d+\)\s+)?(\S+)\s+(\S+)\s*$")
HARNESS_FAIL = re.compile(r"^---- (\S+) stdout ----")
PANIC = re.compile(r"panicked at ([^\s:]+\.rs):\d+")
COMPILE = re.compile(r"^error: could not compile `([^`]+)`")
AGGREGATE = re.compile(r"^every .*succeeded$")
STAMP = re.compile(r"^\d{4}-\d\d-\d\dT[\d:.]+Z ?")
ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")


def base_job(job: str) -> str:
    """`int-linux (2)` → `int-linux`: matrix shards are one job."""
    return re.sub(r"\s*\(.*\)$", "", job)


def log_lines(log: str):
    for raw in log.splitlines():
        yield STAMP.sub("", ANSI.sub("", raw)).rstrip()


POLICY = re.compile(r"^test-policy: ([\w-]+): ")


def classify_log(job: str, log: str) -> list[tuple[str, str]]:
    """(class, detail) pairs a failed job's log shows, for steps whose name does not say what broke."""
    win = "windows" in job
    found: dict[str, str] = {}
    tests: dict[str, str] = {}
    panics: dict[str, str] = {}
    for line in log_lines(log):
        m = NEXTEST_FAIL.match(line)
        if m:
            # The test name alone, as a cargo test harness names it too (`---- name stdout ----`).
            tests.setdefault(f"test:{m.group(2)}", f"{m.group(1)} {m.group(2)}")
            continue
        m = HARNESS_FAIL.match(line)
        if m:
            tests.setdefault(f"test:{m.group(1)}", line.strip())
            continue
        m = PANIC.search(line)
        if m:
            panics.setdefault(f"test:{m.group(1).replace(chr(92), '/')}", line.strip())
            continue
        m = COMPILE.match(line)
        if m:
            found.setdefault("compile-windows" if win else "compile", f"`{m.group(1)}`")
            continue
        m = POLICY.match(line)
        if m:
            found.setdefault(f"test-policy:{m.group(1)}", line.strip())
            continue
        for pat, cls in LOG_CLASSES:
            if pat.search(line):
                found.setdefault(cls, line.strip())
                break
    # A panic names a test only when no test name did (a cargo test target, a helper process).
    found.update(tests or panics)
    return sorted(found.items())


def classify(job: str, steps: list[str], log: str | None) -> list[tuple[str, str]]:
    """(class, detail) pairs of one failed job: by step name where it says what broke, else from the log."""
    out: dict[str, str] = {}
    need_log = False
    if steps and all(AGGREGATE.match(s) for s in steps):
        return []
    steps = [s for s in steps if not AGGREGATE.match(s)]
    for step in steps:
        cls = STEP_CLASSES.get(step)
        if cls is None and step.startswith("clippy"):
            cls = "clippy-windows" if "windows" in job else "clippy"
        if cls:
            out.setdefault(cls, f"step `{step}`")
        else:
            need_log = True
    if need_log or not steps:
        from_log = classify_log(job, log or "")
        for cls, detail in from_log:
            out.setdefault(cls, detail)
        if not from_log:
            for step in steps or ["?"]:
                if step not in STEP_CLASSES and not step.startswith("clippy"):
                    out.setdefault(f"step:{base_job(job)}/{step}", f"step `{step}`")
    return sorted(out.items())


def parse_ledger(text: str) -> list[tuple[list[str], str]]:
    """(class globs, enforcer) per row of the first table whose header has `Class` and `Enforcer` columns."""
    rows, cols = [], None
    for line in text.splitlines():
        if not line.startswith("|"):
            if cols is not None and rows:
                break
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if cols is None:
            if "Class" in cells and "Enforcer" in cells:
                cols = (cells.index("Class"), cells.index("Enforcer"))
            continue
        if set("".join(cells)) <= set("-: "):
            continue
        globs = re.findall(r"`([^`]+)`", cells[cols[0]]) if cols[0] < len(cells) else []
        rows.append((globs, cells[cols[1]] if cols[1] < len(cells) else ""))
    return rows


def enforcer_of(cls: str, ledger: list[tuple[list[str], str]]) -> str | None:
    for globs, enforcer in ledger:
        if any(fnmatch.fnmatchcase(cls, g) for g in globs) and enforcer not in ("", "—", "-"):
            return enforcer
    return None


def occasion(o: dict) -> int:
    """Count a workflow run once, regardless of its failed jobs or shards."""
    return o["run_id"]


def summarize(occurrences: list[dict], ledger, threshold: int, greens: list[str]) -> list[dict]:
    """One entry per class: its runs, its enforcer, flagged = recurring, uncovered, not stopped and not infra. `greens` are
    the creation times of the successful runs."""
    by: dict[str, list[dict]] = {}
    for o in occurrences:
        by.setdefault(o["class"], []).append(o)
    out = []
    for cls, occ in by.items():
        seen = {occasion(o) for o in occ}
        enforcer = enforcer_of(cls, ledger)
        last = max(o["at"] for o in occ)
        stopped = sum(at > last for at in greens) >= STOPPED_AFTER
        out.append({"class": cls, "seen": len(seen), "enforcer": enforcer, "occurrences": occ,
                    "last": last, "stopped": stopped,
                    "flagged": len(seen) >= threshold and enforcer is None and not stopped
                    and not cls.startswith("infra:")})
    return sorted(out, key=lambda s: (not s["flagged"], -s["seen"], s["class"]))


def cell(text: str) -> str:
    return text.replace("|", "\\|").replace("\n", " ")[:160]


def render(summary: list[dict], runs: int, failed: int, workflow: str, threshold: int) -> str:
    lines = [f"## CI failure classes: last {runs} `{workflow}` runs ({failed} failed), recurring on {threshold}+ "
             "runs", "", "| Class | Runs | Enforcer (docs/RULES.md) | Last seen | Example |",
             "|---|---|---|---|---|"]
    for s in summary:
        ex = max(s["occurrences"], key=lambda o: o["at"])
        mark = " **recurring, no enforcer**" if s["flagged"] else " (stopped)" if s["stopped"] else ""
        lines.append(f"| `{s['class']}`{mark} | {s['seen']} | {cell(s['enforcer'] or '—')} | {s['last'][:10]} | "
                     f"[{cell(ex['job'])}]({ex['url']}): {cell(ex['detail'])} |")
    flagged = [s for s in summary if s["flagged"]]
    lines += ["", f"{len(flagged)} recurring class(es) without an enforcer"
              + (": " + ", ".join(f"`{s['class']}`" for s in flagged) if flagged else ".")]
    return "\n".join(lines) + "\n"


def issue_body(s: dict, runs: int, workflow: str) -> str:
    lines = [f"`{s['class']}` failed CI in {s['seen']} separate runs in the last "
             f"{runs} `{workflow}` runs, and docs/RULES.md pairs it with no enforcer.", "",
             "| Run | Commit |",
             "|---|---|"]
    for o in sorted(s["occurrences"], key=lambda o: o["at"], reverse=True)[:30]:
        lines.append(f"| [{o['at'][:10]}]({o['url']}) | `{o['sha'][:8]}` |")
    lines += ["", "AGENTS.md: whoever hits a recurring failure class adds its enforcer and a docs/RULES.md row in the "
              "same PR, at the highest level that works: architecture, then types, then a lint or check that runs "
              "before push (`.githooks/`, `just precheck`), then a test; docs last. The issue closes with that PR.",
              "", ISSUE_MARKER]
    return "\n".join(lines) + "\n"


def tracked(issue: dict) -> bool:
    """An issue this script opened."""
    return (issue["title"].startswith(TITLE) and ISSUE_MARKER in (issue.get("body") or "")
            and (issue.get("user") or {}).get("login") == "github-actions[bot]")


def issue_title(cls: str) -> str:
    if len(TITLE + cls) > 256:
        cls = cls[:180] + "-" + hashlib.sha256(cls.encode()).hexdigest()
    return TITLE + cls


def plan_issues(summary: list[dict], issues: list[dict]) -> list[tuple[str, dict | None, dict | None, str]]:
    """What to do with the issues, open and closed: (`create`, None, class, "") | (`update`, issue, class, "") |
    (`close`, issue, None, why)."""
    classes = {issue_title(s["class"]): s for s in summary}
    plan = []
    for title, s in classes.items():
        same = [i for i in issues if i["title"] == title]
        ours = [i for i in same if tracked(i)]
        if not s["flagged"]:
            continue
        if is_open := next((i for i in ours if i["state"] == "open"), None):
            plan.append(("update", is_open, s, ""))
        elif not any(i["state"] == "open" for i in same) and all(i["closed_at"] < s["last"] for i in ours):
            plan.append(("create", None, s, ""))
    for issue in (i for i in issues if i["state"] == "open" and tracked(i)):
        s = classes.get(issue["title"])
        if s is None or s["stopped"]:
            plan.append(("close", issue, None, f"Stopped: at least {STOPPED_AFTER} green runs since the last failure."))
        elif s["enforcer"]:
            plan.append(("close", issue, None, f"docs/RULES.md now names its enforcer: {s['enforcer']}"))
    return plan


# ---- IO -------------------------------------------------------------------------------------------------------------

def gh(*args: str, stdin: str | None = None) -> str:
    return subprocess.run(["gh", *args], check=True, capture_output=True, text=True, input=stdin).stdout


def token() -> str:
    return os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN") or gh("auth", "token").strip()


def job_log(repo: str, job_id: int, tok: str) -> str:
    req = urllib.request.Request(f"https://api.github.com/repos/{repo}/actions/jobs/{job_id}/logs")
    # The API redirects to blob storage, which must not see the token.
    req.add_unredirected_header("Authorization", f"Bearer {tok}")
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            text = r.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError:
        return ""  # expired or never written: the step name is all there is
    return text


def collect(repo: str, workflow: str, n: int) -> tuple[list[dict], int, list[str]]:
    runs = json.loads(gh("run", "list", "--repo", repo, "--workflow", workflow, "-L", str(n), "--json",
                         "databaseId,headSha,headBranch,conclusion,createdAt,url"))
    failed = [r for r in runs if r["conclusion"] == "failure"]
    tok = token()
    occurrences = []
    for run in failed:
        jobs = json.loads(gh("api", f"repos/{repo}/actions/runs/{run['databaseId']}/jobs?per_page=100&filter=latest"))
        for job in jobs.get("jobs", []):
            if job.get("conclusion") != "failure" or job["name"] in ("ci-passed", "ci-draft", "ci-dispatch"):
                continue  # the verdict only repeats the others
            steps = [s["name"] for s in job.get("steps", []) if s.get("conclusion") == "failure"]
            by_name = all(s in STEP_CLASSES or s.startswith("clippy") for s in steps) and steps
            log = None if by_name else job_log(repo, job["id"], tok)
            for cls, detail in classify(job["name"], steps, log):
                occurrences.append({"class": cls, "detail": detail, "sha": run["headSha"], "branch": run["headBranch"],
                                    "at": run["createdAt"], "url": job.get("html_url") or run["url"],
                                    "job": job["name"], "run_id": run["databaseId"]})
    return occurrences, len(failed), [r["createdAt"] for r in runs if r["conclusion"] == "success"]


def sync_issues(repo: str, summary: list[dict], runs: int, workflow: str) -> None:
    pages = json.loads(gh("api", "--paginate", "--slurp", f"repos/{repo}/issues?state=all&per_page=100"))
    issues = [i for page in pages for i in page if "pull_request" not in i]
    for action, issue, s, why in plan_issues(summary, issues):
        if action == "create":
            title = issue_title(s["class"])
            url = gh("issue", "create", "--repo", repo, "--title", title, "--body-file", "-",
                     stdin=issue_body(s, runs, workflow)).strip()
            print(f"ci-failures: opened {url} {title}", file=sys.stderr)
            continue
        number = str(issue["number"])
        if action == "update":
            gh("issue", "edit", number, "--repo", repo, "--body-file", "-", stdin=issue_body(s, runs, workflow))
        else:
            gh("issue", "close", number, "--repo", repo, "--comment", why)
        print(f"ci-failures: {action} #{number} {issue['title']}", file=sys.stderr)


def arg(argv: list[str], name: str, default: str) -> str:
    return argv[argv.index(name) + 1] if name in argv and argv.index(name) + 1 < len(argv) else default


def main(argv: list[str]) -> int:
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    if "--selftest" in argv:
        return selftest()
    runs, threshold = int(arg(argv, "--runs", "100")), int(arg(argv, "--threshold", "2"))
    workflow = arg(argv, "--workflow", "ci.yml")
    repo = os.environ.get("GITHUB_REPOSITORY") or gh("repo", "view", "--json", "nameWithOwner", "-q",
                                                     ".nameWithOwner").strip()
    occurrences, failed, greens = collect(repo, workflow, runs)
    summary = summarize(occurrences, parse_ledger(LEDGER.read_text(encoding="utf-8")), threshold, greens)
    print(render(summary, runs, failed, workflow, threshold))
    if "--issues" in argv:
        sync_issues(repo, summary, runs, workflow)
    return 0


# ---- selftest -------------------------------------------------------------------------------------------------------

def selftest() -> int:
    failures = []

    def expect(what, got, want):
        if got != want:
            failures.append(f"{what}: got {got!r}, want {want!r}")

    def classes(job, steps, log=None):
        return [c for c, _ in classify(job, steps, log)]

    stamp = "2026-12-18T10:00:00.1234567Z "
    expect("fmt step", classes("linux", ["fmt"]), ["rustfmt"])
    expect("windows clippy", classes("windows", ["clippy"]), ["clippy-windows"])
    expect("linux clippy", classes("lint-linux", ["clippy"]), ["clippy"])
    expect("two named steps", classes("lint-linux", ["file-size", "notices-check"]), ["file-size", "notices-drift"])
    nextest = (f"{stamp}        FAIL [   1.234s] ( 24/47) zookeepr-testkit::e2e_journeys e2e_16::e2e_16_lifecycle_quit\n"
               f"{stamp}thread 'x' panicked at crates/zookeepr-testkit/tests/journeys/e2e_16.rs:279:22:\n"
               f"{stamp}        FAIL [   1.234s] ( 24/47) zookeepr-testkit::e2e_journeys e2e_16::e2e_16_lifecycle_quit\n")
    expect("nextest FAIL names the test, not the panic", classes("int-e2e-linux", ["e2e"], nextest),
           ["test:e2e_16::e2e_16_lifecycle_quit"])
    expect("aggregator steps repeat other jobs", classes("mutants-pr", ["every mutants job succeeded"]), [])
    expect("merged shards", classes("mutants-pr", ["merge the shards", "every mutants job succeeded"],
                                    "**FAIL**: 3 missed mutant(s) in changed code over 6 shard(s)\n"), ["missed-mutants"])
    expect("ui-coverage inside ui-test", classes("ui-windows", ["ui-test (no-gpu)"],
                                                 "error: recipe `ui-coverage` failed on line 480\n"), ["ui-traceability"])
    win_panic = "\x1b[31mthread 'main' panicked at crates\\zookeepr-app\\tests\\ui\\conn.rs:521:17:\x1b[0m\n"
    expect("a bare panic names its file", classes("ui-windows", ["ui-test (no-gpu)"], win_panic),
           ["test:crates/zookeepr-app/tests/ui/conn.rs"])
    expect("harness failure", classes("windows", ["test"], "---- cli::args_tests::parses stdout ----\n"),
           ["test:cli::args_tests::parses"])
    missed = "MISSED   crates/zookeepr/src/term/files.rs:106:25: replace match guard with false in stage\n"
    expect("missed mutants", classes("mutants-pr-shard (5)", ["mutants shard 5/6"], missed), ["missed-mutants"])
    expect("compile error on windows", classes("windows", ["test-unit"], "error: could not compile `zookeepr` (test)\n"),
           ["compile-windows"])
    scope = "mutants-scope: crates/zookeepr/src/new.rs: a logic module outside every glob\n"
    expect("mutants checks", classes("mutants-pr-checks", ["mutants checks"], scope), ["mutants-scope"])
    expect("filter check", classes("mutants-pr-checks", ["mutants checks"],
                                   "error: recipe `mutants-filter-check` failed on line 903\n"), ["mutants-filter"])
    expect("herdr list", classes("deny", ["licenses-check"]), ["licenses"])
    expect("herdr in log", classes("deny", ["x"], "licenses-check [herdr-headers]: a.rs has a Herdr header\n"),
           ["herdr-notices"])
    expect("test-policy rules", classes("test-policy", ["policy"], "test-policy: unit-root-safe: a.rs:3: makes IO\n"
                                        "test-policy: selftest ok\ntest-policy: 1 problem(s)\n"),
           ["test-policy:unit-root-safe"])
    expect("agent docs", classes("test-policy", ["agent docs"]), ["agent-docs"])
    expect("leaked holders", classes("linux", ["test-unit"], "zk-holder-audit: 2 PTY holders of this run outlived "
                                     "their test homes (killed now):\n"), ["leaked-processes"])
    expect("docker", classes("linux", ["Initialize containers"]), ["infra:container"])
    expect("unknown step, empty log", classes("smoke-2204", ["version-glibc-smoke"], ""),
           ["step:smoke-2204/version-glibc-smoke"])
    expect("matrix suffix", base_job("int-linux (2)"), "int-linux")
    expect("passing coverage lines are no failure", classes("test-policy", ["x"], "e2e-coverage: ok at M5 (0 pending)\n"
                                                             "ui-coverage: selftest ok\n"), ["step:test-policy/x"])

    ledger_md = ("# Rules\n\n| Class | Mistake | Enforcer | Runs in | First seen |\n|---|---|---|---|---|\n"
                 "| `rustfmt` | unformatted | `.githooks/pre-commit` | pre-commit | 2026-12-14 |\n"
                 "| `test:*`, `compile` | x | nextest | CI | — |\n| `job-budget` | slow | — | CI | — |\n\n"
                 "| Other | Enforcer |\n|---|---|\n| `clippy` | y |\n")
    ledger = parse_ledger(ledger_md)
    expect("ledger rows", [g for g, _ in ledger], [["rustfmt"], ["test:*", "compile"], ["job-budget"]])
    expect("glob covers", enforcer_of("test:a b", ledger), "nextest")
    expect("— is no enforcer", enforcer_of("job-budget", ledger), None)
    expect("second table ignored", enforcer_of("clippy", ledger), None)

    def occ(cls, branch, sha="s", at="2026-12-18"):
        return {"class": cls, "sha": sha, "at": at, "detail": "d", "branch": branch, "url": "u", "job": "j",
                "run_id": (branch, sha)}

    occurrences = [occ("file-size", "w1"), occ("file-size", "w1", "t", "2026-12-19"), occ("job-budget", "w1"),
                   occ("job-budget", "w2"), occ("rustfmt", "w1"), occ("rustfmt", "w3"), occ("infra:container", "w1"),
                   occ("infra:container", "w2"), occ("workflow-shape", "x"), occ("workflow-shape", "y"),
                   occ("workflow-shape", "z"), occ("clippy", "main", "m1"), occ("clippy", "main", "m2")]
    summary = summarize(occurrences, ledger, 2, [])
    flagged = [s["class"] for s in summary if s["flagged"]]
    expect("flagged: recurring, uncovered, not infra; most branches first", flagged,
           ["workflow-shape", "clippy", "file-size", "job-budget"])
    expect("separate runs on one branch count", next(s["seen"] for s in summary if s["class"] == "file-size"), 2)
    text = render(summary, 100, 5, "ci.yml", 2)
    if "`workflow-shape` **recurring, no enforcer** | 3 |" not in text or "4 recurring class(es)" not in text:
        failures.append(f"render lost the flagged rows:\n{text}")
    body = issue_body(summary[0], 100, "ci.yml")
    if "docs/RULES.md row in the same PR" not in body or body.count("| [2026-12-18](u) | ") != 3:
        failures.append(f"issue body lost the AGENTS.md rule or the evidence rows:\n{body}")
    greens = [f"2026-12-20T{h:02}:00:00Z" for h in range(STOPPED_AFTER)]
    expect("a class followed by enough green runs has stopped",
           [s["class"] for s in summarize(occurrences, ledger, 2, greens) if s["flagged"]], [])
    expect("one green run short", len([s for s in summarize(occurrences, ledger, 2, greens[1:]) if s["flagged"]]), 4)

    def plan(state, issues):
        s = {**summary[0], "last": "2026-12-18T10:00:00Z", **state}
        return [(action, i and i["number"]) for action, i, _, _ in plan_issues([s], issues)]

    issue = {"title": TITLE + "workflow-shape", "body": body, "number": 7, "state": "open", "closed_at": None,
             "user": {"login": "github-actions[bot]"}}
    manual = {**issue, "number": 1, "user": {"login": "maintainer"}}
    other_bot = {**issue, "number": 2, "body": "Other automation"}
    fixed = {**issue, "state": "closed", "closed_at": "2026-12-19T00:00:00Z"}
    stopped, covered = {"flagged": False, "stopped": True}, {"flagged": False, "enforcer": "a check"}
    expect("a new class", plan({}, []), [("create", None)])
    expect("only our issue is updated", plan({}, [manual, other_bot, issue]), [("update", 7)])
    expect("someone else's open issue is enough", plan({}, [manual, other_bot]), [])
    expect("closed as fixed stays closed", plan({}, [fixed]), [])
    expect("it failed again after the fix", plan({"last": "2026-12-20T00:00:00Z"}, [fixed]), [("create", None)])
    expect("stopped", plan(stopped, [manual, other_bot, issue]), [("close", 7)])
    expect("got an enforcer", plan(covered, [issue]), [("close", 7)])
    expect("no longer in the window", [p[0] for p in plan_issues([], [issue, manual, fixed])], ["close"])
    real = parse_ledger(LEDGER.read_text(encoding="utf-8")) if LEDGER.exists() else []
    for cls in ("rustfmt", "clippy-windows", "file-size", "ac-id-duplicate", "workflow-shape", "notices-drift"):
        if enforcer_of(cls, real) is None:
            failures.append(f"docs/RULES.md has no enforcer for `{cls}`")
    for f in failures:
        print(f"ci-failures: selftest: {f}", file=sys.stderr)
    if failures:
        return 1
    print("ci-failures: selftest ok")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
