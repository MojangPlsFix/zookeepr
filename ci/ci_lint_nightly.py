"""ci-lint rules for the nightly test workflows (ROADMAP M2.B1, testing/E2E.md §5.1, §5.4, §5.6), called by
ci/ci-lint.py with itself as `lint` (its err/steps_of/runs_on/job_runs/job_artifacts/check_toolchain_pins helpers).

  e2e-nightly-shape  e2e-nightly.yml exists; `schedule` + `workflow_dispatch` only; env NEXTEST_PROFILE=ci and the
                     toolchain pins (cache-key, zig-pin, tool-pins as ci.yml); build-linux/build-windows upload the
                     ci/nextest-archive.sh bundles for 1 day; int-linux-full and e2e-linux-full: linux's pinned
                     container, `shard: [1, 2, 3, 4]`, `fail-fast: false`, ZOOKEEPR_TEST_SCALE=nightly, `--partition
                     hash:<shard>/4` (e2e: `--tier full`); int-windows-full/e2e-windows-full: windows-2025, nightly
                     scale (e2e: `--tier full`); e2e-wsl: windows-2025, imports WSL1 distros (`ci/wsl/setup.ps1 …
                     -Version 1`), runs `ci/nightly-run.sh <label> e2e-wsl` (never `--wsl2`), and build-linux builds its
                     `test-bins-wsl` (`just e2e-build-wsl`); flake-hunt: `seed: [1..5]`, `e2e --tier fast --seed <seed>`;
                     systemd-linux: ubuntu-24.04 without a container, `loginctl enable-linger`,
                     ZOOKEEPR_TEST_CAPS with `systemd-user`; offline-guard runs ci/offline-run.sh; git-build builds exactly the
                     pins of ci/images/git/Dockerfile and git-matrix runs them plus `distro` with `just
                     git-fixtures-check` and the real-git suites; shell-matrix: `set: [linux-distro, linux-latest,
                     windows]` running INT-07, linux-latest from ci/images/linux/Dockerfile.latest; every job that runs
                     ci/nightly-run.sh also runs it with `--quarantined` under `if: always()`, uploads `junit-*` under
                     `if: always()` for 30 days and `e2e-artifacts-*` on failure for 14 days; `report` needs every other
                     job, runs under `if: always()`, runs ci/e2e-report.py, appends e2e-report.md to the job summary,
                     uploads `e2e-report` under `if: always()` for 90 days, opens flaky issues only on `main`, and
                     fails when a needed job did not succeed
  test-weekly-shape  test-weekly.yml exists; `schedule` + `workflow_dispatch` only; job `flake-review` runs
                     ci/flake-review.py and uploads `flake-report` under `if: always()` for 90 days; `binary-size` and
                     `binary-size-windows` check the sizes with the real release profile
  ci-failures-shape  (AC-BUILD-29) ci-failures.yml exists; triggers `schedule`, `workflow_dispatch` and `workflow_run` of
                     `ci` (`completed`, branches `[main]`) only; top-level `permissions: {}`; its one job `recurring`
                     runs only for a failed workflow_run, has exactly `contents: read`, `actions: read`, `issues: write`,
                     checks out with `persist-credentials: false`, names no secret but `github.token`, and runs
                     ci/ci-failures.py `--selftest` and `--issues`
"""
import json
import re
from pathlib import Path

E2E = "e2e-nightly-shape"
WEEKLY = "test-weekly-shape"
FAILURES = "ci-failures-shape"


def triggers(lint, rule: str, rel: str, doc) -> None:
    on = doc.get("on", doc.get(True)) or {}
    if not isinstance(on, dict) or set(on) != {"schedule", "workflow_dispatch"}:
        lint.err(rule, f"{rel}: triggers must be exactly `schedule` and `workflow_dispatch`, found {sorted(on) if isinstance(on, dict) else on!r}")
    elif not any(isinstance(e, dict) and e.get("cron") for e in (on.get("schedule") or [])):
        lint.err(rule, f"{rel}: `schedule` needs a cron entry")


def uploads(lint, job: dict) -> list[dict]:
    return [s for s in lint.steps_of(job) if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/upload-artifact@")]


def matrix(job: dict, key: str):
    return ((job.get("strategy") or {}).get("matrix") or {}).get(key)


def git_pins(root: Path) -> list[str]:
    p = root / "ci/images/git/Dockerfile"
    text = p.read_text() if p.exists() else ""
    return re.findall(r"^\s*([\w.]+)\)\s.*\bsha=[0-9a-f]{64}", text, re.M)


def check_e2e_nightly(lint, root: Path, rel: str, doc, pins: dict) -> None:
    err = lambda msg: lint.err(E2E, f"{rel}: {msg}")  # noqa: E731
    jobs = doc.get("jobs") or {}
    lint.check_toolchain_pins(rel, doc, pins)
    triggers(lint, E2E, rel, doc)
    if (doc.get("env") or {}).get("NEXTEST_PROFILE") != "ci":
        err("env NEXTEST_PROFILE must be `ci` (the JUnit report every run keeps)")
    need = ["plan", "build-linux", "build-windows", "int-linux-full", "e2e-linux-full", "flake-hunt", "systemd-linux",
            "offline-guard", "git-build", "git-matrix", "shell-build", "shell-matrix", "int-windows-full",
            "e2e-windows-full", "e2e-wsl", "report"]
    for name in need:
        if name not in jobs:
            err(f"job `{name}` is missing")
    for name in ("build-linux", "build-windows"):
        job = jobs.get(name, {})
        if "ci/nextest-archive.sh test-bins" not in lint.job_runs(job):
            err(f"{name} must run `ci/nextest-archive.sh test-bins`")
        if not any((u.get("with") or {}).get("retention-days") == 1 for u in uploads(lint, job)):
            err(f"{name} must upload its test bundle with `retention-days: 1`")

    container = lint.container_of(jobs.get("build-linux") or {})
    if not isinstance(container, str) or not lint.CONTAINER.match(container):
        err("build-linux must run in a pinned `ubuntu:22.04@sha256:` container")
    for name, cmd in (("int-linux-full", "test-int"), ("e2e-linux-full", "e2e --tier full")):
        job = jobs.get(name, {})
        if lint.container_of(job) != container:
            err(f"{name} must run in build-linux's container")
        if matrix(job, "shard") != [1, 2, 3, 4] or (job.get("strategy") or {}).get("fail-fast") is not False:
            err(f"{name} needs `shard: [1, 2, 3, 4]` and `fail-fast: false`")
        if (job.get("env") or {}).get("ZOOKEEPR_TEST_SCALE") != "nightly":
            err(f"{name} must set ZOOKEEPR_TEST_SCALE=nightly")
        want = f'{cmd} --partition "hash:${{{{ matrix.shard }}}}/4"'
        if not re.search(rf"ci/as-user\.sh zk ci/nightly-run\.sh (?!--quarantined)[^\n]* {re.escape(want)}", lint.job_runs(job)):
            err(f"{name} must run `ci/as-user.sh zk ci/nightly-run.sh <label> {want}`")
    for name, cmd in (("int-windows-full", "test-int"), ("e2e-windows-full", "e2e --tier full")):
        job = jobs.get(name, {})
        if lint.runs_on(job) != "windows-2025":
            err(f"{name} must run on windows-2025")
        if (job.get("env") or {}).get("ZOOKEEPR_TEST_SCALE") != "nightly":
            err(f"{name} must set ZOOKEEPR_TEST_SCALE=nightly")
        if not re.search(rf"ci/nightly-run\.sh (?!--quarantined)\S+ {re.escape(cmd)}\s*$", lint.job_runs(job), re.M):
            err(f"{name} must run `ci/nightly-run.sh <label> {cmd}`")

    wsl = jobs.get("e2e-wsl", {})
    wruns = lint.job_runs(wsl)
    if lint.runs_on(wsl) != "windows-2025" or not re.search(r"ci/wsl/setup\.ps1 .*-Version 1\b", wruns):
        err("e2e-wsl must run on windows-2025 and import WSL1 distros (`ci/wsl/setup.ps1 … -Version 1`)")
    if not re.search(r"ci/nightly-run\.sh (?!--quarantined)\S+ e2e-wsl\s*$", wruns, re.M) or "--wsl2" in wruns:
        err("e2e-wsl must run `ci/nightly-run.sh <label> e2e-wsl` (the WSL1 tests, never --wsl2)")
    if "just e2e-build-wsl" not in lint.job_runs(jobs.get("build-linux", {})):
        err("build-linux must build e2e-wsl's musl binaries (`just e2e-build-wsl`)")

    hunt = jobs.get("flake-hunt", {})
    if matrix(hunt, "seed") != [1, 2, 3, 4, 5]:
        err("flake-hunt needs `seed: [1, 2, 3, 4, 5]`")
    if "e2e --tier fast --seed ${{ matrix.seed }}" not in lint.job_runs(hunt):
        err("flake-hunt must run `e2e --tier fast --seed ${{ matrix.seed }}`")

    sysd = jobs.get("systemd-linux", {})
    if lint.runs_on(sysd) != "ubuntu-24.04" or "container" in sysd:
        err("systemd-linux must run on the ubuntu-24.04 VM without a container")
    declared = str((sysd.get("env") or {}).get("ZOOKEEPR_TEST_CAPS", "")).split(",")
    if "loginctl enable-linger" not in lint.job_runs(sysd) or "systemd-user" not in declared:
        err("systemd-linux must `loginctl enable-linger` and declare `systemd-user` in ZOOKEEPR_TEST_CAPS (a skip is a failure)")
    if "ci/offline-run.sh" not in lint.job_runs(jobs.get("offline-guard", {})):
        err("offline-guard must run the suites through ci/offline-run.sh")

    pinned = git_pins(root)
    if not pinned or matrix(jobs.get("git-build", {}), "git") != pinned:
        err(f"git-build matrix `git` must be the pins of ci/images/git/Dockerfile {pinned}")
    gm = jobs.get("git-matrix", {})
    if sorted(map(str, matrix(gm, "git") or [])) != sorted(pinned + ["distro"]):
        err(f"git-matrix matrix `git` must be {pinned + ['distro']}")
    if not re.search(r"ci/nightly-run\.sh (?!--quarantined)[^\n]* git-fixtures-check", lint.job_runs(gm)) or "GIT_SUITES" not in lint.job_runs(gm):
        err("git-matrix must run `git-fixtures-check` and the real-git suites ($GIT_SUITES) through ci/nightly-run.sh")

    sm = jobs.get("shell-matrix", {})
    if matrix(sm, "set") != ["linux-distro", "linux-latest", "windows"]:
        err("shell-matrix needs `set: [linux-distro, linux-latest, windows]`")
    if not re.search(r"ci/nightly-run\.sh (?!--quarantined)[^\n]* test-int INT-07", lint.job_runs(sm)):
        err("shell-matrix must run INT-07 (`ci/nightly-run.sh <label> test-int INT-07`)")
    if "ci/images/linux/Dockerfile.latest" not in lint.job_runs(jobs.get("shell-build", {})):
        err("shell-build must build ci/images/linux/Dockerfile.latest")

    for name, job in jobs.items():
        steps = [s for s in lint.steps_of(job) if isinstance(s, dict)]
        runs = [str(s.get("run", "")) for s in steps]
        if not any("ci/nightly-run.sh" in r or "ci/offline-run.sh" in r for r in runs):
            continue
        if not any("--quarantined" in str(s.get("run", "")) and "always()" in str(s.get("if", "")) for s in steps):
            err(f"{name} must run its quarantined tests (`--quarantined`) in a separate step under `if: always()`")
        ups = {str((u.get("with") or {}).get("name", "")): u for u in uploads(lint, job)}
        junit = [u for n, u in ups.items() if n.startswith("junit-")]
        if not junit or not all("always()" in str(u.get("if", "")) and (u.get("with") or {}).get("retention-days") == 30 for u in junit):
            err(f"{name} must upload `junit-*` under `if: always()` with `retention-days: 30`")
        arts = [u for n, u in ups.items() if n.startswith("e2e-artifacts-")]
        if not arts or not all("failure()" in str(u.get("if", "")) and (u.get("with") or {}).get("retention-days") == 14 for u in arts):
            err(f"{name} must upload `e2e-artifacts-*` on failure with `retention-days: 14`")

    report = jobs.get("report", {})
    needs = report.get("needs")
    needs = [needs] if isinstance(needs, str) else list(needs or [])
    missing = sorted(set(jobs) - {"report"} - set(needs))
    if missing:
        err(f"report must need every other job, missing {missing}")
    if "always()" not in str(report.get("if", "")):
        err("report needs `if: always()`")
    rruns = lint.job_runs(report)
    if "ci/e2e-report.py report" not in rruns or not re.search(r"e2e-report\.md.*GITHUB_STEP_SUMMARY", rruns):
        err("report must run `ci/e2e-report.py report` and append e2e-report.md to $GITHUB_STEP_SUMMARY")
    if not any((u.get("with") or {}).get("name") == "e2e-report" and "always()" in str(u.get("if", ""))
               and (u.get("with") or {}).get("retention-days") == 90 for u in uploads(lint, report)):
        err("report must upload `e2e-report` under `if: always()` with `retention-days: 90`")
    issue_steps = [s for s in lint.steps_of(report) if isinstance(s, dict) and "ci/e2e-report.py issues" in str(s.get("run", ""))]
    if not issue_steps or any(str(s.get("if", "")) != "github.ref == 'refs/heads/main'" for s in issue_steps):
        err("report must open flaky issues (`ci/e2e-report.py issues`) only under `if: github.ref == 'refs/heads/main'`")
    if "toJSON(needs)" not in json.dumps(report) or "select(.value.result != \\\"success\\\")" not in json.dumps(report):
        err("report must fail when a needed job did not succeed")


def check_test_weekly(lint, rel: str, doc, pins: dict) -> None:
    jobs = doc.get("jobs") or {}
    triggers(lint, WEEKLY, rel, doc)
    lint.check_toolchain_pins(rel, doc, pins)
    for name, needle in (("binary-size", "just size-check"), ("binary-size-windows", "ci/size-check.py ")):
        job = jobs.get(name) or {}
        if needle not in lint.job_runs(job):
            lint.err(WEEKLY, f"{rel}: job `{name}` must run `{needle.strip()}` (AC-BUD-16)")
        if "CARGO_PROFILE_RELEASE" in json.dumps([doc.get("env"), job]):
            lint.err(WEEKLY, f"{rel}: job `{name}` must build with the release profile as it is")
    fr = jobs.get("flake-review")
    if fr is None:
        lint.err(WEEKLY, f"{rel}: job `flake-review` is missing")
        return
    if "ci/flake-review.py" not in lint.job_runs(fr):
        lint.err(WEEKLY, f"{rel}: flake-review must run ci/flake-review.py")
    if not any((u.get("with") or {}).get("name") == "flake-report" and "always()" in str(u.get("if", ""))
               and (u.get("with") or {}).get("retention-days") == 90 for u in uploads(lint, fr)):
        lint.err(WEEKLY, f"{rel}: flake-review must upload `flake-report` under `if: always()` with `retention-days: 90`")


def check_ci_failures(lint, rel: str, text: str, doc) -> None:
    def err(msg: str) -> None:
        lint.err(FAILURES, f"{rel}: {msg}")

    on = doc.get("on", doc.get(True)) or {}
    if not isinstance(on, dict) or set(on) != {"schedule", "workflow_dispatch", "workflow_run"}:
        err("triggers must be exactly `schedule`, `workflow_dispatch` and `workflow_run`")
    run = (on.get("workflow_run") or {}) if isinstance(on, dict) else {}
    if run.get("workflows") != ["ci"] or run.get("types") != ["completed"] or run.get("branches") != ["main"]:
        err("`workflow_run` must follow `workflows: [ci]`, `types: [completed]`, `branches: [main]`")
    if doc.get("permissions") != {}:
        err("top-level `permissions: {}` is required (the job grants its own)")
    jobs = doc.get("jobs") or {}
    job = jobs.get("recurring")
    if set(jobs) != {"recurring"} or job is None:
        err("exactly one job, `recurring`, is expected")
        return
    if job.get("permissions") != {"contents": "read", "actions": "read", "issues": "write"}:
        err("job `recurring` must have exactly `contents: read`, `actions: read`, `issues: write`")
    condition = "".join(str(job.get("if", "")).split())
    if condition != ("github.event_name!='workflow_run'||"
                     "(github.event.workflow_run.event=='push'&&github.event.workflow_run.conclusion=='failure')"):
        err("job `recurring` must run only for a failed main-branch push (or the schedule and dispatch)")
    for s in lint.steps_of(job):
        if str(s.get("uses", "")).startswith("actions/checkout@") and \
                (s.get("with") or {}).get("persist-credentials") is not False:
            err("checkout must set `persist-credentials: false`")
    if re.search(r"\$\{\{\s*secrets\.", text):
        err("no secret may be named; the job uses `github.token`")
    runs = lint.job_runs(job)
    if "ci/ci-failures.py --selftest" not in runs or not re.search(r"ci/ci-failures\.py\b[^\n]*--issues", runs):
        err("job `recurring` must run `ci/ci-failures.py --selftest` and `ci/ci-failures.py … --issues`")


def check(lint, pins: dict) -> None:
    root = lint.ROOT
    path = root / ".github/workflows/ci-failures.yml"
    if not path.exists():
        lint.err(FAILURES, ".github/workflows/ci-failures.yml does not exist")
    else:
        doc = lint.load_yaml(path)
        if doc is not None:
            check_ci_failures(lint, str(path.relative_to(root)), path.read_text(), doc)
    for name, rule in (("e2e-nightly.yml", E2E), ("test-weekly.yml", WEEKLY)):
        path = root / ".github/workflows" / name
        if not path.exists():
            lint.err(rule, f".github/workflows/{name} does not exist")
            continue
        doc = lint.load_yaml(path)
        if doc is None:
            continue
        rel = str(path.relative_to(root))
        if name == "e2e-nightly.yml":
            check_e2e_nightly(lint, root, rel, doc, pins)
        else:
            check_test_weekly(lint, rel, doc, pins)
