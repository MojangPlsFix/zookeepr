#!/usr/bin/env python3
"""The test gates of release.yml (ROADMAP M5.B6 `e2e-gate`, M5.X6 `mutation-gate`; testing/E2E.md §5.1; D18a, D18b).

  python3 ci/release-gate.py e2e --sha SHA --ref REF --prerelease true|false --out DIR --evidence-url URL
  python3 ci/release-gate.py mutants --sha SHA --ref REF --out DIR
  python3 ci/release-gate.py --selftest

Both gates judge a run of e2e-nightly.yml / mutants-weekly.yml (`gh`, GH_TOKEN and GH_REPO from the environment):
  - a completed run of the tagged commit SHA that qualifies is used (newest first); otherwise a run still in progress is
    watched until it ends; with no run at all the workflow is dispatched on REF (once) and its run watched. Only
    `schedule` and `workflow_dispatch` runs count.
  - e2e: a run qualifies when every group of REQUIRED_E2E has every job the nightly workflow declares for it (a
    matrix group is one job `<group> (<values>)` per leg; needs `yq`) and all of them succeeded: the e2e journeys and, since DECISIONS 2026-12-22, the nightly's int, systemd, offline,
    git and shell jobs (not `flake-hunt` or `report`). A group with a leg missing, skipped or cancelled has no
    verdict and fails the gate by name; no group is ever waived (`e2e-wsl` is the WSL1 job on GitHub's runner,
    DECISIONS 2026-12-17). The
    WSL2-only tests run on the user's PC (`just win-e2e-wsl2`), whose result is the git note WSL2_NOTES of SHA
    (fetched from origin): a stable tag needs a `pass` record of SHA, a pre-release without one passes with a warning
    in its release notes, and a `fail` record (or one of another commit) fails every tag. Writes DIR/e2e-report.md
    (the gate result over the nightly's report) and DIR/notes-e2e.md (its line of the release body: the result, a link
    and the warning, never the report).
  - mutants: the last good weekly run counts too (DECISIONS 2026-12-25): one of an ancestor of SHA, at most
    MUTANTS_MAX_AGE_DAYS old, whose `report` job is green as well. What changed since then passed `mutants-pr` in the
    modules of ci/mutants-critical.txt. A run of SHA itself comes first.
    A run qualifies when every shard job `shard (k)` succeeded (a shard with missed mutants succeeds: the
    ratio judges them) and its artifacts hold every `mutants-shard-k` (the shard count is read from the weekly
    workflow). They are downloaded to DIR/shards; ci/mutants-report.sh `--full-tree`, the one place the 90 %
    threshold lives, judges them in the next step of the job and fails a shard without a readable result or a
    successful baseline, and a run that judged no mutant.
Exit codes: 0 gate passed, 1 gate failed, 64 usage.
"""
import itertools
import json
import os
import re
import subprocess
import sys
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
E2E_WORKFLOW = "e2e-nightly.yml"
MUTANTS_WORKFLOW = "mutants-weekly.yml"
# A week between two runs, and three days for a late or red one to be repeated.
MUTANTS_MAX_AGE_DAYS = 10
REQUIRED_E2E = ("e2e-linux-full", "e2e-windows-full", "e2e-wsl", "int-linux-full", "int-windows-full",
                "systemd-linux", "offline-guard", "git-matrix", "shell-matrix")
# The local WSL2 run's record (ci/win.sh wsl2-record): JSON with `commit` and `result` (`pass` | `fail`).
WSL2_NOTES = "refs/notes/e2e-wsl2"
EVENTS = ("schedule", "workflow_dispatch")
APPEAR_POLLS = 60
APPEAR_SECONDS = 5


class GateError(Exception):
    pass


# ---- pure decisions ----------------------------------------------------------------------------------------------

def matrix_legs(workflow: dict, groups: tuple) -> dict:
    """{group: [job name]}: the job names a run of `workflow` (parsed YAML) has for each group, one per matrix leg."""
    legs = {}
    for group in groups:
        job = (workflow.get("jobs") or {}).get(group)
        if job is None:
            raise GateError(f"{E2E_WORKFLOW}: no job `{group}`")
        matrix = (job.get("strategy") or {}).get("matrix")
        if matrix is None:
            legs[group] = [group]
            continue
        axes = {k: v for k, v in matrix.items() if k != "include"} if isinstance(matrix, dict) else {}
        # `include` may only add properties to legs the lists already make; anything else would be a leg unknown here.
        readable = bool(axes) and "exclude" not in axes and all(isinstance(v, list) for v in axes.values()) and all(
            all(k in entry and entry[k] in v for k, v in axes.items()) for entry in matrix.get("include") or [])
        if not readable:
            raise GateError(f"{E2E_WORKFLOW}: cannot read the matrix of `{group}`")
        legs[group] = [f"{group} ({', '.join(map(str, leg))})" for leg in itertools.product(*axes.values())]
    return legs


def group_state(jobs: list, group: str, expected: list) -> tuple[str, str]:
    """(state, detail) of a job group: red, pending, none (a job of `expected` missing, skipped or cancelled) or
    green."""
    mine = [j for j in jobs if j.get("name") == group or str(j.get("name", "")).startswith(group + " (")]
    if not mine:
        return "none", "no job in the run, so no verdict"
    red = [j["name"] for j in mine if j.get("status") == "completed" and j.get("conclusion") in ("failure", "timed_out")]
    if red:
        return "red", "failed: " + ", ".join(sorted(red))
    pending = [j["name"] for j in mine if j.get("status") != "completed"]
    if pending:
        return "pending", "not finished: " + ", ".join(sorted(pending))
    missing = [name for name in expected if name not in {j["name"] for j in mine}]
    if missing:
        return "none", "no verdict, no job in the run for: " + ", ".join(missing)
    unverified = [f'{j["name"]} ({j.get("conclusion")})' for j in mine if j.get("conclusion") != "success"]
    if unverified:
        return "none", "no verdict, not run to the end: " + ", ".join(sorted(unverified))
    return "green", f"{len(mine)} job(s) succeeded"


def judge_e2e(jobs: list, legs: dict) -> dict:
    """{"ok", "groups": {name: (state, detail)}, "problems": [str]} for one nightly run's jobs."""
    groups, problems = {}, []
    for group in REQUIRED_E2E:
        state, detail = group_state(jobs, group, legs[group])
        groups[group] = (state, detail)
        if state != "green":
            problems.append(f"{group}: {detail}")
    return {"ok": not problems, "groups": groups, "problems": problems}


def judge_wsl2(note: str | None, sha: str, prerelease: bool) -> dict:
    """{"ok", "state", "detail"} of the WSL2 record `note` (the text of SHA's WSL2_NOTES note, None without one)."""
    if note is None:
        if prerelease:
            return {"ok": True, "state": "waived", "detail": "no WSL2 record for this commit (pre-release)"}
        return {"ok": False, "state": "none", "detail": f"no WSL2 record ({WSL2_NOTES}) for this commit: run "
                                                      "`just win-e2e-wsl2` on it and push the note"}
    try:
        record = json.loads(note)
    except ValueError:
        record = None
    if not isinstance(record, dict):
        return {"ok": False, "state": "red", "detail": "the WSL2 record is not a JSON object"}
    if record.get("commit") != sha:
        return {"ok": False, "state": "red", "detail": f"the WSL2 record names commit {record.get('commit')!r}"}
    if record.get("result") != "pass":
        return {"ok": False, "state": "red", "detail": f"the WSL2 run failed ({record.get('finished', '?')})"}
    return {"ok": True, "state": "green", "detail": f"passed {record.get('finished', '?')} on {record.get('host', '?')}"}


def eligible(runs: list, sha: str) -> list:
    """The runs of SHA that count, newest first."""
    mine = [r for r in runs if r.get("headSha") == sha and r.get("event") in EVENTS]
    return sorted(mine, key=lambda r: (r.get("createdAt", ""), r.get("databaseId", 0)), reverse=True)


def decide(runs: list, sha: str, judge) -> tuple:
    """("use", run, verdict) | ("wait", run) | ("dispatch",) | ("fail", run, verdict).
    judge(run) -> verdict dict with "ok"; it is asked for completed runs only."""
    mine = eligible(runs, sha)
    if not mine:
        return ("dispatch",)
    done = [r for r in mine if r.get("status") == "completed"]
    verdicts = {}
    for run in done:
        verdicts[run["databaseId"]] = judge(run)
        if verdicts[run["databaseId"]]["ok"]:
            return ("use", run, verdicts[run["databaseId"]])
    active = [r for r in mine if r.get("status") != "completed"]
    if active:
        return ("wait", active[0])
    return ("fail", done[0], verdicts[done[0]["databaseId"]])


def e2e_header(sha: str, run: dict, verdict: dict, wsl2: dict, prerelease: bool) -> str:
    rows = [f"| `{g}` | {s} | {d} |" for g, (s, d) in verdict["groups"].items()]
    rows.append(f"| WSL2 record (`just win-e2e-wsl2`) | {wsl2['state']} | {wsl2['detail']} |")
    ok = verdict["ok"] and wsl2["ok"]
    out = [f"## e2e-gate: {'passed' if ok else 'FAILED'}", "",
           f"Commit `{sha}`, nightly run {run.get('url', run.get('databaseId'))} "
           f"({'pre-release' if prerelease else 'release'}).", "",
           "| Group | Result | Detail |", "|---|---|---|", *rows, ""]
    if wsl2["state"] == "waived":
        out += ["**WARNING: the WSL2-only tests were not run for this commit.** " + wsl2_note(), ""]
    return "\n".join(out)


def wsl2_note() -> str:
    return ("The WSL journeys ran under WSL1 in CI (`e2e-wsl`), but the steps only WSL2 has (the VM idle shutdown and "
            "the keeper across it, `wsl --shutdown` and its recovery, systemd, WSLg) were not verified by automation: "
            "this pre-release was published without a WSL2 record (`just win-e2e-wsl2`).")


def e2e_notes(wsl2: dict, evidence_url: str) -> str:
    """The tests' line of the release body; the full report is an artifact of the run."""
    line = f"**Tests:** all release checks passed ([run]({evidence_url}))."
    if wsl2["state"] == "waived":
        line += (" The steps only WSL2 has (idle shutdown, `wsl --shutdown` and recovery, systemd, WSLg) were not covered "
                 "by automated tests for this version.")
    return line + "\n"


def shard_count(workflow_text: str) -> int:
    counts = set(re.findall(r"--shard \$\{\{ matrix\.k \}\}/(\d+)", workflow_text))
    if len(counts) != 1:
        raise GateError(f"{MUTANTS_WORKFLOW}: cannot read the shard count (found {sorted(counts)})")
    return int(counts.pop())


def recent_runs(runs: list, sha: str, now: datetime, is_ancestor) -> list:
    """The completed runs of other commits that may stand for SHA, newest first: of an ancestor of it whose last run is
    young enough (a scheduled run of a commit that was green already ends at once, and stands for the older one)."""
    oldest = (now - timedelta(days=MUTANTS_MAX_AGE_DAYS)).strftime("%Y-%m-%dT%H:%M:%SZ")
    done = [r for r in runs if r.get("event") in EVENTS and r.get("status") == "completed" and r.get("headSha") != sha]
    young = {r["headSha"] for r in done if r.get("createdAt", "") >= oldest}
    mine = [r for r in done if r["headSha"] in young]
    mine.sort(key=lambda r: r["createdAt"], reverse=True)
    return [r for r in mine if is_ancestor(r["headSha"])]


def judge_mutants(jobs: list, artifact_names: list, shards: int, reported: bool = False) -> dict:
    """{"ok", "problems": [str]} for one full mutation run: every shard job succeeded and uploaded its results, and with
    `reported` its own `report` job (the 90 %) is green too."""
    problems = []
    if reported:
        state, detail = group_state(jobs, "report", ["report"])
        if state != "green":
            problems.append(f"report: {detail}")
    for k in range(shards):
        state, detail = group_state(jobs, f"shard ({k})", [f"shard ({k})"])
        if state != "green":
            problems.append(f"shard ({k}): {detail}")
    missing = [f"mutants-shard-{k}" for k in range(shards) if f"mutants-shard-{k}" not in artifact_names]
    if missing:
        problems.append("no artifact: " + ", ".join(missing))
    return {"ok": not problems, "problems": problems}


# ---- gh ------------------------------------------------------------------------------------------------------------

def gh(*args: str) -> str:
    done = subprocess.run(["gh", *args], capture_output=True, text=True)
    if done.returncode != 0:
        raise GateError(f"gh {' '.join(args)}: {done.stderr.strip() or done.stdout.strip()}")
    return done.stdout


def list_runs(workflow: str, sha: str | None) -> list:
    """The runs of `workflow`, of the commit SHA or (None) of any."""
    fields = "databaseId,status,conclusion,event,headSha,createdAt,url"
    commit = ("--commit", sha) if sha else ()
    return json.loads(gh("run", "list", "--workflow", workflow, *commit, "--limit", "50", "--json", fields))


def is_ancestor(old: str, new: str) -> bool:
    """Whether the commit `old` is in the history of `new` (GitHub's compare: the job's checkout is shallow)."""
    repo = os.environ["GH_REPO"]
    return gh("api", f"repos/{repo}/compare/{old}...{new}?per_page=1", "--jq", ".status").strip() in ("ahead", "identical")


def run_jobs(run_id: int) -> list:
    return json.loads(gh("run", "view", str(run_id), "--json", "jobs"))["jobs"]


def load_workflow(name: str) -> dict:
    """The parsed workflow of the checked-out (tagged) commit."""
    path = ROOT / ".github/workflows" / name
    done = subprocess.run(["yq", "-o=json", ".", str(path)], capture_output=True, text=True)
    if done.returncode != 0:
        raise GateError(f"yq {name}: {done.stderr.strip()}")
    return json.loads(done.stdout)


def run_artifacts(run_id: int) -> list:
    repo = os.environ["GH_REPO"]
    page = json.loads(gh("api", f"repos/{repo}/actions/runs/{run_id}/artifacts?per_page=100"))
    return [a["name"] for a in page["artifacts"] if not a.get("expired")]


def acquire(workflow: str, sha: str, ref: str, judge, sleep=time.sleep, runs_of=list_runs, dispatch=None, watch=None):
    """The qualifying run of `workflow` for SHA, dispatching and watching as the module doc says.
    Returns (run, verdict); raises GateError when the newest completed run does not qualify."""
    dispatch = dispatch or (lambda: gh("workflow", "run", workflow, "--ref", ref))
    watch = watch or (lambda rid: subprocess.run(["gh", "run", "watch", str(rid), "--interval", "60"], check=False))
    dispatched, polls = False, 0
    while True:
        choice = decide(runs_of(workflow, sha), sha, judge)
        if choice[0] == "use":
            return choice[1], choice[2]
        if choice[0] == "fail":
            raise GateError(f"{workflow} run {choice[1].get('url')} for {sha} does not qualify:\n  - "
                            + "\n  - ".join(choice[2]["problems"]))
        if choice[0] == "wait":
            print(f"release-gate: waiting for {workflow} run {choice[1].get('url')}", flush=True)
            watch(choice[1]["databaseId"])
            continue
        if not dispatched:
            print(f"release-gate: no {workflow} run for {sha}: dispatching it on {ref}", flush=True)
            dispatch()
            dispatched = True
        polls += 1
        if polls > APPEAR_POLLS:
            raise GateError(f"dispatched {workflow} on {ref}, but no run of {sha} appeared "
                            f"(is {ref} at {sha}? does the token have `actions: write`?)")
        sleep(APPEAR_SECONDS)


# ---- gates ---------------------------------------------------------------------------------------------------------

def wsl2_record(sha: str) -> str | None:
    """The text of SHA's WSL2_NOTES note, fetched from origin; None when there is none."""
    fetch = subprocess.run(["git", "fetch", "--quiet", "origin", f"+{WSL2_NOTES}:{WSL2_NOTES}"], capture_output=True,
                           text=True)
    if fetch.returncode != 0:
        print(f"release-gate: no {WSL2_NOTES} on origin ({fetch.stderr.strip()})", flush=True)
        return None
    show = subprocess.run(["git", "notes", f"--ref={WSL2_NOTES}", "show", sha], capture_output=True, text=True)
    return show.stdout if show.returncode == 0 else None


def gate_e2e(sha: str, ref: str, prerelease: bool, out: Path, evidence_url: str) -> int:
    wsl2 = judge_wsl2(wsl2_record(sha), sha, prerelease)
    try:
        legs = matrix_legs(load_workflow(E2E_WORKFLOW), REQUIRED_E2E)

        def judge(run):
            return judge_e2e(run_jobs(run["databaseId"]), legs)

        run, verdict = acquire(E2E_WORKFLOW, sha, ref, judge)
        out.mkdir(parents=True, exist_ok=True)
        gh("run", "download", str(run["databaseId"]), "--name", "e2e-report", "--dir", str(out / "nightly"))
        report = (out / "nightly" / "e2e-report.md").read_text()
    except (GateError, OSError) as e:
        print(f"release-gate: e2e-gate FAILED: {e}", file=sys.stderr)
        return 1
    header = e2e_header(sha, run, verdict, wsl2, prerelease)
    (out / "e2e-report.md").write_text(header + "\n" + report)
    (out / "notes-e2e.md").write_text(e2e_notes(wsl2, evidence_url))
    print(header)
    if not wsl2["ok"]:
        print(f"release-gate: e2e-gate FAILED: {wsl2['detail']}", file=sys.stderr)
        return 1
    if wsl2["state"] == "waived":
        print("::warning title=e2e-gate::no WSL2 record for this commit; waived for a pre-release. Release notes say so.")
    return 0


def gate_mutants(sha: str, ref: str, out: Path) -> int:
    shards = shard_count((ROOT / ".github/workflows" / MUTANTS_WORKFLOW).read_text())

    def judge(run, reported=False):
        return judge_mutants(run_jobs(run["databaseId"]), run_artifacts(run["databaseId"]), shards, reported)

    try:
        run = None
        if not eligible(list_runs(MUTANTS_WORKFLOW, sha), sha):
            recent = recent_runs(list_runs(MUTANTS_WORKFLOW, None), sha, datetime.now(timezone.utc),
                                 lambda old: is_ancestor(old, sha))
            run = next((r for r in recent if judge(r, reported=True)["ok"]), None)
        if run is None:
            run, _ = acquire(MUTANTS_WORKFLOW, sha, ref, judge)
        gh("run", "download", str(run["databaseId"]), "--pattern", "mutants-shard-*", "--dir", str(out / "shards"))
    except GateError as e:
        print(f"release-gate: mutation-gate FAILED: {e}", file=sys.stderr)
        return 1
    print(f"release-gate: mutation shards of {run.get('url')} ({run['headSha']}, {run['createdAt']}) downloaded to "
          f"{out / 'shards'}")
    return 0


# ---- selftest ------------------------------------------------------------------------------------------------------

def selftest() -> int:
    failures = []

    def check(cond, what):
        if not cond:
            failures.append(what)

    def job(name, conclusion="success", status="completed"):
        return {"name": name, "status": status, "conclusion": conclusion}

    # the legs are what the nightly workflow declares; `include` only adds properties to them
    legs = matrix_legs(load_workflow(E2E_WORKFLOW), REQUIRED_E2E)
    check(legs["e2e-wsl"] == ["e2e-wsl"] and len(legs["int-linux-full"]) > 1, f"legs: {legs}")
    two = {"matrix": {"a": [1, 2], "b": ["x"], "include": [{"a": 1, "b": "x", "extra": "e"}]}}
    check(matrix_legs({"jobs": {"g": {"strategy": two}}}, ("g",)) == {"g": ["g (1, x)", "g (2, x)"]}, "two axes")
    for matrix in ({"include": [{"a": 1}]}, {"a": [1], "include": [{"a": 2}]}, {"a": [1], "exclude": []},
                   "${{ fromJSON(needs.plan.outputs.matrix) }}"):
        try:
            matrix_legs({"jobs": {"g": {"strategy": {"matrix": matrix}}}}, ("g",))
            check(False, f"an unreadable matrix must fail: {matrix}")
        except GateError:
            pass
    full = [job(name) for names in legs.values() for name in names]
    check(judge_e2e(full, legs)["ok"], "all green passes")
    # every leg of every group is required, and green; flake-hunt and report are not
    for group, names in legs.items():
        for name in names:
            rest = [j for j in full if j["name"] != name]
            v = judge_e2e(rest, legs)
            want = (f"{group}: no job in the run, so no verdict" if len(names) == 1
                    else f"{group}: no verdict, no job in the run for: {name}")
            check(v["problems"] == [want], f"{name} absent: {v}")
            v = judge_e2e(rest + [job(name, "failure")], legs)
            check(v["problems"] == [f"{group}: failed: {name}"], f"{name} red: {v}")
            for conclusion in ("skipped", "cancelled", "timed_out"):
                check(not judge_e2e(rest + [job(name, conclusion)], legs)["ok"], f"{name} {conclusion}")
    check(judge_e2e(full + [job("flake-hunt (1)", "failure"), job("report", "failure")], legs)["ok"], "flake, report")
    one = ["g (1)"]
    check(group_state([job("g (1)", None, "in_progress")], "g", one)[0] == "pending", "pending")
    check(group_state([job("gish")], "g", ["g"])[0] == "none", "a group is not a name prefix")
    # the local WSL2 record: needed by a stable tag, waived on a pre-release, a failure or another commit fails both
    passed = json.dumps({"commit": "s1", "result": "pass", "finished": "t", "host": "PC"})
    check(judge_wsl2(passed, "s1", False) == {"ok": True, "state": "green", "detail": "passed t on PC"}, "pass record")
    check(not judge_wsl2(None, "s1", False)["ok"], "a stable tag needs the record")
    check(judge_wsl2(None, "s1", True)["state"] == "waived" and judge_wsl2(None, "s1", True)["ok"], "alpha waiver")
    failed = json.dumps({"commit": "s1", "result": "fail"})
    for prerelease in (False, True):
        check(not judge_wsl2(failed, "s1", prerelease)["ok"], f"a failed record fails (prerelease {prerelease})")
        check(not judge_wsl2(passed, "s2", prerelease)["ok"], f"another commit's record fails (prerelease {prerelease})")
        check(not judge_wsl2("not json", "s1", prerelease)["ok"], f"garbage fails (prerelease {prerelease})")

    # run choice
    def run(i, status="completed", event="schedule", sha="s1", at="2026-12-17T02:30:00Z"):
        return {"databaseId": i, "status": status, "event": event, "headSha": sha, "createdAt": at, "url": f"u{i}"}

    ok, bad = {"ok": True}, {"ok": False, "problems": ["x"]}
    verdicts = {1: bad, 2: ok, 3: bad}
    judge = lambda r: verdicts[r["databaseId"]]  # noqa: E731
    check(decide([], "s1", judge) == ("dispatch",), "no run dispatches")
    check(decide([run(1, sha="other"), run(2, event="push")], "s1", judge) == ("dispatch",), "other commits and events do not count")
    check(decide([run(1), run(2, at="2026-12-16T02:30:00Z")], "s1", judge)[:2] == ("use", run(2, at="2026-12-16T02:30:00Z")), "an older green run is used")
    check(decide([run(1), run(3, status="in_progress")], "s1", judge)[0] == "wait", "an active run is awaited when nothing is green")
    check(decide([run(2), run(3, status="in_progress")], "s1", judge)[0] == "use", "green beats waiting")
    check(decide([run(1), run(3, at="2026-12-18T00:00:00Z")], "s1", judge)[0:2] == ("fail", run(3, at="2026-12-18T00:00:00Z")), "newest red run fails")

    # the acquire loop dispatches once, polls for the run, watches it, then judges it
    state = {"runs": [], "dispatched": 0, "watched": []}

    def runs_of(_w, _s):
        return list(state["runs"])

    def dispatch():
        state["dispatched"] += 1
        state["runs"] = [run(2, status="in_progress", event="workflow_dispatch")]

    def watch(rid):
        state["watched"].append(rid)
        state["runs"] = [run(rid, event="workflow_dispatch")]

    got, _ = acquire("w", "s1", "refs/tags/v1", judge, sleep=lambda _s: None, runs_of=runs_of, dispatch=dispatch, watch=watch)
    check(got["databaseId"] == 2 and state["dispatched"] == 1 and state["watched"] == [2], f"acquire: {state}")
    try:
        acquire("w", "s1", "r", judge, sleep=lambda _s: None, runs_of=lambda _w, _s: [], dispatch=lambda: None, watch=watch)
        check(False, "a dispatch that never appears must fail")
    except GateError as e:
        check("no run of s1 appeared" in str(e), f"appear message: {e}")
    try:
        acquire("w", "s1", "r", judge, runs_of=lambda _w, _s: [run(1)], sleep=lambda _s: None)
        check(False, "a red run must fail")
    except GateError as e:
        check("does not qualify" in str(e) and "x" in str(e), f"fail message: {e}")

    # the release body's line and the report's header
    waived = e2e_notes(judge_wsl2(None, "abc", True), "URL")
    check("[run](URL)" in waived and "not covered" in waived and waived.count("\n") == 1, f"waived notes: {waived}")
    full_notes = e2e_notes(judge_wsl2(passed.replace("s1", "abc"), "abc", False), "URL")
    check("[run](URL)" in full_notes and "not covered" not in full_notes, f"notes: {full_notes}")
    head = e2e_header("abc", run(2), judge_e2e(full, legs), judge_wsl2(None, "abc", True), True)
    check("WARNING: the WSL2-only tests were not run" in head and "| waived |" in head, f"waiver text: {head}")
    check(head.startswith("## e2e-gate: passed"), f"a waived record passes an alpha: {head}")
    green = e2e_header("abc", run(2), judge_e2e(full, legs), judge_wsl2(passed.replace("s1", "abc"), "abc", False), False)
    check("WARNING" not in green and green.startswith("## e2e-gate: passed"), f"no warning with a record: {green}")
    check(e2e_header("abc", run(2), judge_e2e(full, legs), judge_wsl2(None, "abc", False), False).startswith(
        "## e2e-gate: FAILED"), "a stable tag without a record fails")

    # mutants
    wf = "run: ci/mutants-gate.sh shard --shard ${{ matrix.k }}/8 --sharding round-robin"
    check(shard_count(wf) == 8, "shard count")
    for bad_wf in ("nothing", wf + "\n" + wf.replace("/8", "/7")):
        try:
            shard_count(bad_wf)
            check(False, "shard count must be unambiguous")
        except GateError:
            pass
    names = [f"mutants-shard-{k}" for k in range(8)] + ["mutants-report"]
    shards = [job(f"shard ({k})") for k in range(8)]
    # the report job (red below 90 %) and the canary do not decide whether the run counts: the gate judges the ratio
    others = [job("report", "failure"), job("mutants-canary", "failure")]
    check(judge_mutants(shards + others, names, 8)["ok"], "all shards")
    for conclusion in ("failure", "timed_out", "cancelled", "skipped"):
        v = judge_mutants(shards[:7] + [job("shard (7)", conclusion)] + others, names, 8)
        check(not v["ok"] and v["problems"][0].startswith("shard (7): "), f"a shard job {conclusion}: {v}")
    v = judge_mutants(shards[:7] + others, names, 8)
    check(v["problems"] == ["shard (7): no job in the run, so no verdict"], f"a missing shard job: {v}")
    v = judge_mutants(shards + others, names[:3] + names[4:], 8)
    check(v["problems"] == ["no artifact: mutants-shard-3"], f"a missing shard artifact: {v}")
    check(not judge_mutants(shards, names, 9)["ok"], "more shards than jobs and artifacts")
    # the last good weekly run of an ancestor: its own verdict must be green too
    check(judge_mutants(shards + [job("report")], names, 8, reported=True)["ok"], "a good weekly run")
    v = judge_mutants(shards + others, names, 8, reported=True)
    check(v["problems"] == ["report: failed: report"], f"a weekly run below the threshold: {v}")
    check(not judge_mutants(shards, names, 8, reported=True)["ok"], "a weekly run without a report")
    now = datetime(2026, 12, 25, 12, tzinfo=timezone.utc)
    weekly = [run(1, sha="old", at="2026-12-15T11:59:59Z"), run(2, sha="a", at="2026-12-19T02:37:00Z"),
              run(3, sha="b", at="2026-12-20T02:37:00Z"), run(4, sha="side", at="2026-12-21T02:37:00Z"),
              run(5, sha="c", status="in_progress", at="2026-12-22T02:37:00Z"), run(6, sha="d", event="push"),
              run(7, sha="s1", at="2026-12-23T02:37:00Z"), run(8, sha="a", at="2026-12-05T02:37:00Z")]
    got = recent_runs(weekly, "s1", now, lambda old: old != "side")
    check([r["databaseId"] for r in got] == [3, 2, 8], f"recent runs: {got}")

    for f in failures:
        print(f"release-gate selftest: FAIL: {f}", file=sys.stderr)
    print("release-gate selftest: " + ("FAIL" if failures else "ok"))
    return 1 if failures else 0


def arg_map(args: list, names: tuple) -> dict:
    if len(args) != 2 * len(names) or any(args[2 * i] != f"--{n}" for i, n in enumerate(names)):
        raise ValueError
    return {n: args[2 * i + 1] for i, n in enumerate(names)}


def main() -> int:
    args = sys.argv[1:]
    try:
        if args == ["--selftest"]:
            return selftest()
        if args and args[0] == "e2e":
            a = arg_map(args[1:], ("sha", "ref", "prerelease", "out", "evidence-url"))
            if a["prerelease"] not in ("true", "false"):
                raise ValueError
            return gate_e2e(a["sha"], a["ref"], a["prerelease"] == "true", Path(a["out"]), a["evidence-url"])
        if args and args[0] == "mutants":
            a = arg_map(args[1:], ("sha", "ref", "out"))
            return gate_mutants(a["sha"], a["ref"], Path(a["out"]))
    except ValueError:
        pass
    print(__doc__, file=sys.stderr)
    return 64


if __name__ == "__main__":
    sys.exit(main())
