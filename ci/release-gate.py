#!/usr/bin/env python3
"""The test gates of release.yml (ROADMAP M5.B6 `e2e-gate`, M5.X6 `mutation-gate`; testing/E2E.md §5.1; D18a, D18b).

  python3 ci/release-gate.py e2e --sha SHA --ref REF --prerelease true|false --out DIR --evidence-url URL
  python3 ci/release-gate.py mutants --sha SHA --ref REF --out DIR
  python3 ci/release-gate.py --selftest

Both gates judge the nightly run of the tagged commit SHA (`gh`, GH_TOKEN and GH_REPO from the environment):
  - a completed `e2e-nightly.yml` / `mutants-nightly.yml` run of SHA that qualifies is used (newest first); otherwise a
    run still in progress is watched until it ends; with no run at all the workflow is dispatched on REF (once) and
    its run watched. Only `schedule` and `workflow_dispatch` runs count.
  - e2e: a run qualifies when every group of REQUIRED_E2E has jobs and all of them succeeded (a matrix group is its
    jobs `<group> (<shard>)`). A group with no job, or only skipped or cancelled jobs, has no verdict and fails the
    gate by name. On a pre-release only, `e2e-wsl` with no verdict is waived (the self-hosted WSL runner of M3.B2 may
    not exist yet): the gate passes with a warning and the release notes say so; a failed `e2e-wsl` still fails, and
    the Linux and Windows groups are never waived. Writes DIR/e2e-report.md (the gate result over the nightly's report)
    and DIR/notes-e2e.md (its "Test report" section of the release body, within GitHub's body limit).
  - mutants: a run qualifies when its artifacts hold every `mutants-shard-k` (the shard count is read from the
    nightly workflow). They are downloaded to DIR/shards; ci/mutants-report.sh, the one place the 90 % threshold
    lives, judges them in the next step of the job.
Exit codes: 0 gate passed, 1 gate failed, 64 usage.
"""
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
E2E_WORKFLOW = "e2e-nightly.yml"
MUTANTS_WORKFLOW = "mutants-nightly.yml"
REQUIRED_E2E = ("e2e-linux-full", "e2e-windows-full", "e2e-wsl")
WAIVABLE_E2E = "e2e-wsl"
EVENTS = ("schedule", "workflow_dispatch")
# GitHub caps a release body at 125 000 characters; the changelog section and the install notes take the rest.
NOTES_LIMIT = 100_000
APPEAR_POLLS = 60
APPEAR_SECONDS = 5


class GateError(Exception):
    pass


# ---- pure decisions ----------------------------------------------------------------------------------------------

def group_state(jobs: list, group: str) -> tuple[str, str]:
    """(state, detail) of a job group: red, pending, none (no job, or only skipped/cancelled ones) or green."""
    mine = [j for j in jobs if j.get("name") == group or str(j.get("name", "")).startswith(group + " (")]
    if not mine:
        return "none", "no job in the run, so no verdict"
    red = [j["name"] for j in mine if j.get("status") == "completed" and j.get("conclusion") in ("failure", "timed_out")]
    if red:
        return "red", "failed: " + ", ".join(sorted(red))
    pending = [j["name"] for j in mine if j.get("status") != "completed"]
    if pending:
        return "pending", "not finished: " + ", ".join(sorted(pending))
    unverified = [f'{j["name"]} ({j.get("conclusion")})' for j in mine if j.get("conclusion") != "success"]
    if unverified:
        return "none", "no verdict, not run to the end: " + ", ".join(sorted(unverified))
    return "green", f"{len(mine)} job(s) succeeded"


def judge_e2e(jobs: list, prerelease: bool) -> dict:
    """{"ok", "groups": {name: (state, detail)}, "waived": [name], "problems": [str]} for one nightly run's jobs."""
    groups, waived, problems = {}, [], []
    for group in REQUIRED_E2E:
        state, detail = group_state(jobs, group)
        groups[group] = (state, detail)
        if state == "green":
            continue
        if state == "none" and prerelease and group == WAIVABLE_E2E:
            waived.append(group)
            continue
        problems.append(f"{group}: {detail}")
    return {"ok": not problems, "groups": groups, "waived": waived, "problems": problems}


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


def truncate_report(text: str, limit: int, link: str) -> str:
    """text cut at a line boundary to fit `limit` characters, with a pointer to the full file when it was cut."""
    if len(text) <= limit:
        return text
    tail = f"\n\n… cut at {limit:,} characters; the full e2e-report.md is the `e2e-gate` artifact of {link}\n"
    room = max(limit - len(tail), 0)
    cut = text[:room]
    nl = cut.rfind("\n")
    return (cut[:nl] if nl > 0 else cut) + tail


def e2e_header(sha: str, run: dict, verdict: dict, prerelease: bool) -> str:
    rows = "\n".join(f"| `{g}` | {'waived (no verdict)' if g in verdict['waived'] else s} | {d} |"
                     for g, (s, d) in verdict["groups"].items())
    out = [f"## e2e-gate: {'passed' if verdict['ok'] else 'FAILED'}", "",
           f"Commit `{sha}`, nightly run {run.get('url', run.get('databaseId'))} "
           f"({'pre-release' if prerelease else 'release'}).", "",
           "| Group | Result | Detail |", "|---|---|---|", rows, ""]
    for g in verdict["waived"]:
        out += [f"**WARNING: `{g}` was not run for this commit.** " + wsl_note(), ""]
    return "\n".join(out)


def wsl_note() -> str:
    return ("The WSL journeys (E2E-20 … E2E-23 and the WSL variants of E2E-03, E2E-04, E2E-14 and E2E-15) were not "
            "verified by automation: this pre-release was published without an `e2e-wsl` verdict, because the "
            "self-hosted WSL runner is not available.")


def e2e_notes(header: str, report: str, evidence_url: str) -> str:
    body = "### Test report\n\n" + header.replace("## e2e-gate", "#### e2e-gate", 1) + "\n" + report
    return truncate_report(body, NOTES_LIMIT, evidence_url).rstrip("\n") + "\n"


def shard_count(workflow_text: str) -> int:
    counts = set(re.findall(r"--shard \$\{\{ matrix\.k \}\}/(\d+)", workflow_text))
    if len(counts) != 1:
        raise GateError(f"{MUTANTS_WORKFLOW}: cannot read the shard count (found {sorted(counts)})")
    return int(counts.pop())


def complete_shards(artifact_names: list, shards: int) -> bool:
    return {f"mutants-shard-{k}" for k in range(shards)} <= set(artifact_names)


# ---- gh ------------------------------------------------------------------------------------------------------------

def gh(*args: str) -> str:
    done = subprocess.run(["gh", *args], capture_output=True, text=True)
    if done.returncode != 0:
        raise GateError(f"gh {' '.join(args)}: {done.stderr.strip() or done.stdout.strip()}")
    return done.stdout


def list_runs(workflow: str, sha: str) -> list:
    fields = "databaseId,status,conclusion,event,headSha,createdAt,url"
    return json.loads(gh("run", "list", "--workflow", workflow, "--commit", sha, "--limit", "50", "--json", fields))


def run_jobs(run_id: int) -> list:
    return json.loads(gh("run", "view", str(run_id), "--json", "jobs"))["jobs"]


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

def gate_e2e(sha: str, ref: str, prerelease: bool, out: Path, evidence_url: str) -> int:
    def judge(run):
        return judge_e2e(run_jobs(run["databaseId"]), prerelease)

    try:
        run, verdict = acquire(E2E_WORKFLOW, sha, ref, judge)
        out.mkdir(parents=True, exist_ok=True)
        gh("run", "download", str(run["databaseId"]), "--name", "e2e-report", "--dir", str(out / "nightly"))
        report = (out / "nightly" / "e2e-report.md").read_text()
    except (GateError, OSError) as e:
        print(f"release-gate: e2e-gate FAILED: {e}", file=sys.stderr)
        return 1
    header = e2e_header(sha, run, verdict, prerelease)
    (out / "e2e-report.md").write_text(header + "\n" + report)
    (out / "notes-e2e.md").write_text(e2e_notes(header, report, evidence_url))
    print(header)
    for g in verdict["waived"]:
        print(f"::warning title=e2e-gate::{g} has no verdict; waived for a pre-release. Release notes say so.")
    return 0


def gate_mutants(sha: str, ref: str, out: Path) -> int:
    shards = shard_count((ROOT / ".github/workflows" / MUTANTS_WORKFLOW).read_text())

    def judge(run):
        have = run_artifacts(run["databaseId"])
        ok = complete_shards(have, shards)
        return {"ok": ok, "problems": [] if ok else [f"artifacts {sorted(have)} lack some of the {shards} mutants-shard-k"]}

    try:
        run, _ = acquire(MUTANTS_WORKFLOW, sha, ref, judge)
        gh("run", "download", str(run["databaseId"]), "--pattern", "mutants-shard-*", "--dir", str(out / "shards"))
    except GateError as e:
        print(f"release-gate: mutation-gate FAILED: {e}", file=sys.stderr)
        return 1
    print(f"release-gate: mutation shards of {run.get('url')} downloaded to {out / 'shards'}")
    return 0


# ---- selftest ------------------------------------------------------------------------------------------------------

def selftest() -> int:
    failures = []

    def check(cond, what):
        if not cond:
            failures.append(what)

    def job(name, conclusion="success", status="completed"):
        return {"name": name, "status": status, "conclusion": conclusion}

    full = [job("e2e-linux-full (1)"), job("e2e-linux-full (2)"), job("e2e-windows-full"), job("e2e-wsl")]
    check(judge_e2e(full, False)["ok"], "all green passes")
    # a shard failing, or any shard not finishing, is red/pending for the group
    red = [job("e2e-linux-full (1)"), job("e2e-linux-full (2)", "failure"), job("e2e-windows-full"), job("e2e-wsl")]
    v = judge_e2e(red, True)
    check(not v["ok"] and v["problems"] == ["e2e-linux-full: failed: e2e-linux-full (2)"], f"red shard: {v}")
    check(group_state([job("e2e-linux-full (1)", None, "in_progress")], "e2e-linux-full")[0] == "pending", "pending")
    check(group_state([job("e2e-linux-fullish")], "e2e-linux-full")[0] == "none", "a group is not a name prefix")
    check(group_state([job("e2e-linux-full (1)", "skipped")], "e2e-linux-full")[0] == "none", "skipped has no verdict")
    # the WSL group: explicit failure on a stable tag, waived only without a verdict on a pre-release
    no_wsl = full[:3]
    v = judge_e2e(no_wsl, False)
    check(not v["ok"] and v["problems"] == ["e2e-wsl: no job in the run, so no verdict"], f"stable, no wsl: {v}")
    v = judge_e2e(no_wsl, True)
    check(v["ok"] and v["waived"] == ["e2e-wsl"], f"alpha, no wsl: {v}")
    for conclusion in ("skipped", "cancelled"):
        v = judge_e2e(full[:3] + [job("e2e-wsl", conclusion)], True)
        check(v["ok"] and v["waived"] == ["e2e-wsl"], f"alpha, wsl {conclusion}: {v}")
        check(not judge_e2e(full[:3] + [job("e2e-wsl", conclusion)], False)["ok"], f"stable, wsl {conclusion}")
    for conclusion in ("failure", "timed_out"):
        check(not judge_e2e(full[:3] + [job("e2e-wsl", conclusion)], True)["ok"], f"alpha, wsl {conclusion} is real")
    check(not judge_e2e([job("e2e-linux-full (1)"), job("e2e-wsl")], True)["ok"], "windows is never waived")
    check(not judge_e2e(full[:2] + [job("e2e-wsl")], True)["ok"], "windows absent fails an alpha")
    check(not judge_e2e([job("e2e-windows-full"), job("e2e-wsl")], True)["ok"], "linux absent fails an alpha")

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

    # report text and body limit
    text = "".join(f"line {i}\n" for i in range(10_000))
    cut = truncate_report(text, 1000, "URL")
    check(len(cut) <= 1000 and cut.endswith("artifact of URL\n") and "line 0\n" in cut, f"truncate: {len(cut)}")
    check(not cut.split("\n\n… cut")[0].endswith("line 9999") and "\nline " in cut, "cut at a line")
    check(truncate_report("short\n", 1000, "URL") == "short\n", "short text is kept")
    notes = e2e_notes("## e2e-gate: passed\n", text, "URL")
    check(len(notes) <= NOTES_LIMIT and notes.startswith("### Test report\n\n#### e2e-gate: passed"), "notes shape and limit")
    head = e2e_header("abc", run(2), judge_e2e(no_wsl, True), True)
    check("WARNING: `e2e-wsl` was not run" in head and "waived (no verdict)" in head, f"waiver text: {head}")
    check("WARNING" not in e2e_header("abc", run(2), judge_e2e(full, True), True), "no warning when wsl ran")

    # mutants
    wf = "run: ci/mutants-gate.sh shard --shard ${{ matrix.k }}/8 --sharding round-robin"
    check(shard_count(wf) == 8, "shard count")
    for bad_wf in ("nothing", wf + "\n" + wf.replace("/8", "/7")):
        try:
            shard_count(bad_wf)
            check(False, "shard count must be unambiguous")
        except GateError:
            pass
    names = [f"mutants-shard-{k}" for k in range(8)]
    check(complete_shards(names + ["mutants-report"], 8), "all shards")
    check(not complete_shards(names[:7] + ["mutants-report"], 8), "a missing shard")
    check(not complete_shards(names, 9), "more shards than artifacts")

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
