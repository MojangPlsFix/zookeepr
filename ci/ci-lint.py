#!/usr/bin/env python3
"""Workflow-shape lints (`just ci-lint`; ROADMAP M0.B6, AC-BUILD-10, AC-BUILD-22 job shape).

Checks .github/workflows/*.yml and .github/actions/*/action.yml. Later tasks extend RULES (M2.B1: e2e-nightly-shape,
M2.X2: mutants-weekly-shape, M5.B1/B4: release-shape and ui-smoke in ci/ci_lint_release.py, M5.B6: e2e-gate, M5.X6:
release-mutation-gate, test-caps in ci/ci_lint_caps.py). Every violation prints `ci-lint: <rule>: <message>`.
Needs python3 and `yq` (mikefarah, preinstalled on GitHub runners) to read YAML; runs `actionlint` when installed
(CI_LINT_REQUIRE_ACTIONLINT=1 makes a missing actionlint or shellcheck an error; CI's deny job and `just precheck` set it).

Rules:
  yaml-parses            every workflow and action file parses (and passes actionlint when available)
  pinned-actions         every `uses:` is owner/repo[/path]@<40 hex> (local ./ paths and digest-pinned docker:// excepted)
  no-continue-on-error   no workflow or action uses `continue-on-error` (M0.B5b removed the windows job's)
  no-22.04-runner        no job runs on ubuntu-22.04
  concurrency            every workflow cancels in-progress runs, a scheduled test run waits for them
  scheduled-run          e2e-nightly.yml and mutants-weekly.yml end at once on schedule when a green run covered the commit
                         (ci/scheduled-run.sh in `plan`, which every job needs) and take few runners (`max-parallel`)
  no-retries             no `--retries` flag, no nextest profile with retries > 0
  no-issues              no workflow may write issues (`issues: write`, `write-all`): an issue is for what a person decides
  test-hooks-kept        after a job built `zookeepr` with `test-hooks`, no later `cargo build|test|run -p zookeepr` (debug)
                         drops the feature
  recipes-exist          every `just <recipe>` a workflow runs exists in the justfile
  ci-jobs                ci.yml defines deny, changes, linux, smoke-2204, windows, release-windows and the mutants-pr jobs on
                         the documented runners; the Linux build and test jobs run in one digest-pinned ghcr.io `ci-linux`
                         image, smoke-2204 in the `ci-linux-smoke` image of the same repository
  cache-key              Rust caches go through ./.github/actions/rust-cache (its key ignores our own manifests), whose key
                         (or shared-key) names the Zig and ghostty versions (Windows jobs: ghostty only); the workflow's
                         GHOSTTY_VT_VERSION equals the justfile's
  cache-save             every rust-cache step saves on `main` only (`save-if: ${{ github.ref == 'refs/heads/main' }}`) or
                         never (`save-if: "false"`): pull requests restore main's caches instead of evicting them
  zig-pin                ci.yml ZIG_VERSION/ZIG_SHA256 are set and the setup-zig action verifies the hash
  tool-pins              cargo-tools crates pin cargo-nextest and cargo-mutants to the justfile's versions
  mutants-pr-shape       gated on `mutants`, no paths filter, no continue-on-error; the sharded PR gate: `mutants-pr-checks`
                         runs `just mutants-skips-check`, `mutants-scope-check`, `mutants-filter-check` and `mutants-selftest`;
                         `mutants-pr-plan` runs ci/mutants-critical-diff.sh against `github.event.pull_request.base.sha`,
                         ci/mutants-pr-plan.sh (shard count from the mutant count) and uploads `mutants-pr-diff`;
                         `mutants-pr-shard` (`fail-fast: false`,
                         matrix `k` from the plan, <= 60 min) runs `ci/mutants-gate.sh pr <diff> --shard k/n --sharding
                         round-robin --no-shuffle` and uploads `mutants-pr-shard-k` under `if: always()`; `mutants-pr` (the gate:
                         `if: always()`, needs the other three) runs ci/mutants-pr-merge.sh and fails on any needed job that
                         did not succeed. ci-passed lists all four (the `ci-passed` rule)
  mutants-weekly-shape  (AC-BUILD-25, M2.X2) mutants-weekly.yml: `schedule` + `workflow_dispatch` only; job `shard`: ubuntu-24.04,
                         `fail-fast: false`, matrix `k` = 0..N-1, every shard runs `ci/mutants-gate.sh shard --shard k/N
                         --part "$PART"` with N = the matrix size and PART from job `plan`, and uploads `mutants.out` as
                         `mutants-shard-k` under `if: always()`; job `report`: `needs: shard`, `if: always()`, downloads
                         `mutants-shard-*`, runs ci/mutants-report.sh, appends report.md to the job summary, uploads
                         `mutants-report` under `if: always()`, and fails when the shard job did not succeed; job
                         `mutants-canary` runs `just mutants-selftest` and `just mutants-canary`; the toolchain pins follow
                         the same rules as ci.yml (cache-key, zig-pin, tool-pins)
  boundary-and-lint      test-policy runs `just boundary-check`; deny runs `just ci-lint`
  dogfood                dogfood-linux (linux's image, as `zk`) and dogfood-windows need their build job and run
                         `ci/run-archived.sh test-bins dogfood-check` over its bundle; test-policy runs ci/tests/dogfood_env.sh
  e2e-pr-shape           (AC-BUILD-10, M1.B1) int-e2e-linux: ubuntu-24.04, linux's image, `needs: linux`, the `test-bins-linux`
                         bundle run through ci/run-archived.sh as user `zk` (ci/as-user.sh): `test-int`, then `e2e --tier fast`
                         under `if: ${{ !cancelled() }}`, `ci/budget.sh linux 600`; int-e2e-windows: windows-2025,
                         `needs: windows`, `test-bins-windows`, the same two runs, `ci/budget.sh windows 900`; linux/windows run
                         `just e2e-build`, `ci/nextest-archive.sh`, the unit tier from that archive and the doctests with the
                         archive's features, upload the bundle and export `warm` from the rust-cache step; lint-linux,
                         release-linux and musl-linux run beside linux, smoke-2204 and test-policy need release-linux and
                         musl-linux, and every Linux job ends with `ci/budget.sh linux 600`; test-policy: ubuntu-24.04, runs
                         ci/test-policy.py, `just boundary-check` and `just no-test-hooks`; no job in any workflow names a
                         self-hosted runner
  changes-gate           (#9, DECISIONS 2026-12-25) `changes` runs ci/affected.py (its selftest first) with the event and the
                         draft state and exports its outputs; every gated job tests exactly the output JOB_GATES names and
                         needs `changes`; deny, changes and test-policy always run (test-policy under `!cancelled()`,
                         `changes` successful); int-e2e-linux passes `int` and `e2e` on; e2e-wsl runs on windows-2025,
                         imports its distros with `ci/wsl/setup.ps1 … -Version 1` and runs `ci/run-archived.sh test-bins
                         e2e-wsl` (never `--wsl2`); the workflow also runs on `ready_for_review`
  ui-suite               (M1.U0, ui/TEST-PLAN.md §7) ui-linux: ubuntu-24.04, linux's pinned container, runs `just ui-soft-vk`
                         (lavapipe, adapter asserted); ui-windows: windows-2025, runs `ui-test` out of windows' bundle with
                         `ZOOKEEPR_TEST_UI_BACKEND: no-gpu`; both end with `ci/budget.sh <since> <limit> …` and upload
                         target/ui-report on failure
  ci-passed              the `ci-passed` job (the `main` ruleset's required check) has `if: always()`, lists every other ci.yml
                         job in `needs`, runs ci/ci-passed.sh with GATES equal to JOB_GATES, and is called `ci-draft` on a
                         draft and `ci-dispatch` when started by hand: neither may satisfy the ruleset
  smoke-packages         smoke-2204 (and release.yml's smoke-linux) runs `ci/smoke-2204.sh cli` (the static `zookeepr
                         --version`) before it installs ci/runtime-packages.txt (ci/ci_lint_release.py)
  release-shape, ui-smoke  release.yml and the `--smoke` runs (M5.B1, M5.B4): see ci/ci_lint_release.py
  ci-image               ci/images/linux/Dockerfile is `FROM` a pinned `ubuntu:22.04@sha256:` and installs with
                         ci/provision-linux.sh (its package lists exist); ci-image.yml (`packages: write`) builds its `ci` and
                         `smoke` targets into the repository of ci.yml's images and triggers on every file ci/image-inputs.sh
                         hashes; linux and smoke-2204 run `ci/image-inputs.sh --check`
  m0-checks              (M0.B4, B5a/B5b, B7) lint-linux and windows run `just fetch-selftest` after `just fetch`; lint-linux
                         runs `just install-bindgen` (bindgen-cli at the justfile's pin) and then `just bindings-check` after
                         `just fetch`; deny runs `just licenses-check`
"""
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SHA40 = re.compile(r"^[0-9a-f]{40}$")
CONTAINER = re.compile(r"^ubuntu:22\.04@sha256:[0-9a-f]{64}$")
# ci.yml's Linux images (ci/images/linux/Dockerfile, published by ci-image.yml): group 1 is the repository.
CI_IMAGE = re.compile(r"^(ghcr\.io/[a-z0-9_.-]+/[a-z0-9_.-]+)/ci-linux@sha256:[0-9a-f]{64}$")
SMOKE_IMAGE = re.compile(r"^(ghcr\.io/[a-z0-9_.-]+/[a-z0-9_.-]+)/ci-linux-smoke@sha256:[0-9a-f]{64}$")
SAVE_IF_MAIN = "${{ github.ref == 'refs/heads/main' }}"
CACHE_ACTION = "./.github/actions/rust-cache"
# The output of ci.yml's `changes` job that lets each job run; the jobs not named here run on every change.
JOB_GATES = {
    "linux": "code", "lint-linux": "code", "int-e2e-linux": "code", "ui-linux": "ui",
    "windows": "windows", "int-e2e-windows": "windows", "ui-windows": "windows", "e2e-wsl": "wsl",
    "release-linux": "full", "musl-linux": "full", "smoke-2204": "full", "release-windows": "full",
    "release-allowlist": "full", "dogfood-linux": "full", "dogfood-windows": "full",
    "mutants-pr-checks": "mutants", "mutants-pr-plan": "mutants", "mutants-pr-shard": "mutants", "mutants-pr": "mutants",
}
CI_PASSED_NAME = "${{ github.event_name == 'workflow_dispatch' && 'ci-dispatch' || github.event.pull_request.draft && 'ci-draft' || 'ci-passed' }}"
errors: list[str] = []


def err(rule: str, msg: str) -> None:
    errors.append(f"ci-lint: {rule}: {msg}")


def load_yaml(path: Path):
    if not shutil.which("yq"):
        print("ci-lint: yq is required to read YAML (https://github.com/mikefarah/yq)", file=sys.stderr)
        sys.exit(2)
    r = subprocess.run(["yq", "-o=json", ".", str(path)], capture_output=True, text=True)
    if r.returncode != 0:
        err("yaml-parses", f"{path.relative_to(ROOT)}: {r.stderr.strip()}")
        return None
    return json.loads(r.stdout)


def walk(node, path=()):
    """Yield (path, key, value) for every mapping entry at any depth."""
    if isinstance(node, dict):
        for k, v in node.items():
            yield path, k, v
            yield from walk(v, path + (k,))
    elif isinstance(node, list):
        for i, v in enumerate(node):
            yield from walk(v, path + (i,))


def steps_of(job: dict):
    s = job.get("steps")
    return s if isinstance(s, list) else []


def runs_on(job: dict) -> str:
    r = job.get("runs-on")
    return r if isinstance(r, str) else json.dumps(r)


def justfile_pins() -> dict:
    text = (ROOT / "justfile").read_text()
    pins = {}
    for m in re.finditer(r'^(?:export )?([A-Z0-9_]+) := "([^"]*)"', text, re.M):
        pins[m.group(1)] = m.group(2)
    return pins


def justfile_recipes() -> set:
    r = subprocess.run(["just", "--dump", "--dump-format", "json"], capture_output=True, text=True, cwd=ROOT)
    if r.returncode != 0:
        print(f"ci-lint: `just --dump` failed: {r.stderr.strip()}", file=sys.stderr)
        sys.exit(2)
    return set(json.loads(r.stdout)["recipes"])


def check_uses(rel: str, doc) -> None:
    for p, k, v in walk(doc):
        if k != "uses" or not isinstance(v, str):
            continue
        if v.startswith("./"):
            continue
        if v.startswith("docker://"):
            if not re.search(r"@sha256:[0-9a-f]{64}$", v):
                err("pinned-actions", f"{rel}: `uses: {v}` is not pinned by digest")
            continue
        m = re.fullmatch(r"[\w.-]+/[\w.-]+(?:/[\w./-]+)?@([^\s]+)", v)
        if not m or not SHA40.match(m.group(1)):
            err("pinned-actions", f"{rel}: `uses: {v}` is not pinned by a 40-hex commit SHA")


def check_continue_on_error(rel: str, doc) -> None:
    for p, k, _ in walk(doc):
        if k == "continue-on-error":
            err("no-continue-on-error", f"{rel}: `continue-on-error` at {'/'.join(map(str, p)) or 'top level'}")


def check_no_issues(rel: str, doc) -> None:
    for p, k, v in walk(doc):
        if k == "permissions" and (v == "write-all" or isinstance(v, dict) and v.get("issues") == "write"):
            err("no-issues", f"{rel}: `issues: write` at {'/'.join(map(str, p)) or 'top level'}: report in the job "
                             "summary; an issue is for what a person has to decide (docs/RULES.md)")


def check_test_hooks_kept(rel: str, name: str, job: dict) -> None:
    """Cargo rebuilds the package's `zookeepr` for every build, run and integration test, so once a job built it with
    `test-hooks`, a later command without the feature swaps in the plain binary under the steps that need the hooks."""
    hooked = False
    for step in steps_of(job):
        run = str(step.get("run", "")) if isinstance(step, dict) else ""
        for command in re.findall(r"\bcargo\s+(?:build|test|run)\b[^\n;&|]*", run.replace("\\\n", " ")):
            if not re.search(r"(?:\s-p|\s--package)[\s=]+zookeepr(?![\w-])", command) or "--release" in command:
                continue
            if "test-hooks" in command:
                hooked = True
            elif hooked:
                err("test-hooks-kept", f"{rel}: job {name}: `{command.strip()}` replaces the `test-hooks` binary an "
                                       "earlier step built: add `--features test-hooks`")


# A scheduled run gives way: it waits for the one in progress, starts only on a commit no green run covers, and takes few
# runners, so a pull request does not queue behind it.
NOT_ON_SCHEDULE = "${{ github.event_name != 'schedule' }}"


def check_scheduled(rel: str, doc) -> None:
    """scheduled-run: e2e-nightly.yml and mutants-weekly.yml."""
    jobs = doc.get("jobs") or {}
    if not re.search(rf"^ci/scheduled-run\.sh {re.escape(Path(rel).name)} \| tee -a \"\$GITHUB_OUTPUT\"$", job_runs(jobs.get("plan", {})), re.M):
        err("scheduled-run", f"{rel}: job `plan` must run `ci/scheduled-run.sh {Path(rel).name}` into $GITHUB_OUTPUT")
    for name, job in jobs.items():
        needs, cond = needs_list(job), str(job.get("if", ""))
        gated = "needs.plan.outputs.run" in cond
        if name != "plan" and ("plan" not in needs or not (gated or (not cond and len(needs) > 1) or "build-linux.result" in cond)):
            err("scheduled-run", f"{rel}: job `{name}` must need `plan` and start only when its output `run` allows it")
        if "strategy" in job and not re.fullmatch(r"\$\{\{ github\.event_name == 'schedule' && [1-6] \|\| \d+ \}\}",
                                                  str(job["strategy"].get("max-parallel"))):
            err("scheduled-run", f"{rel}: job `{name}` needs `max-parallel` of at most 6 on `schedule`")


def check_workflow_generic(rel: str, text: str, doc, recipes: set) -> None:
    check_uses(rel, doc)
    check_continue_on_error(rel, doc)
    check_no_issues(rel, doc)
    conc = doc.get("concurrency")
    cancel = {".github/workflows/e2e-nightly.yml": NOT_ON_SCHEDULE,
              ".github/workflows/mutants-weekly.yml": NOT_ON_SCHEDULE}.get(rel, True)
    if not isinstance(conc, dict) or conc.get("cancel-in-progress") != cancel:
        err("concurrency", f"{rel}: needs top-level `concurrency` with `cancel-in-progress: {str(cancel).lower()}`")
    for name, job in (doc.get("jobs") or {}).items():
        if "ubuntu-22.04" in runs_on(job):
            err("no-22.04-runner", f"{rel}: job {name} runs on ubuntu-22.04 (use ubuntu-24.04 and a pinned container)")
        check_test_hooks_kept(rel, name, job)
        for s in steps_of(job):
            run = str(s.get("run", "")) if isinstance(s, dict) else ""
            for m in re.finditer(r"(?:^|[;&|(]\s*|\n\s*)just\s+([^\n;&|]+)", run):
                for word in m.group(1).split():
                    if word.startswith("-") or "=" in word or "$" in word:
                        continue
                    if word not in recipes:
                        err("recipes-exist", f"{rel}: job {name} runs `just {word}`, which is not a justfile recipe")
                    break
    if re.search(r"--retries\b", text):
        err("no-retries", f"{rel}: passes --retries (a flaky test is fixed, never retried)")


def check_toolchain_pins(rel: str, doc, pins: dict) -> None:
    """cache-key, zig-pin and tool-pins for one workflow: its env pins mirror the justfile and every job uses them."""
    jobs = doc.get("jobs") or {}
    env = doc.get("env") or {}
    if str(env.get("GHOSTTY_VT_VERSION")) != pins.get("GHOSTTY_VT_VERSION"):
        err("cache-key", f"{rel}: env GHOSTTY_VT_VERSION {env.get('GHOSTTY_VT_VERSION')!r} != justfile {pins.get('GHOSTTY_VT_VERSION')!r}")
    if not re.fullmatch(r"\d+\.\d+\.\d+", str(env.get("ZIG_VERSION", ""))) or not re.fullmatch(r"[0-9a-f]{64}", str(env.get("ZIG_SHA256", ""))):
        err("zig-pin", f"{rel}: env ZIG_VERSION (x.y.z) and ZIG_SHA256 (64 hex) must be set")
    zig_action = (ROOT / ".github/actions/setup-zig/action.yml").read_text() if (ROOT / ".github/actions/setup-zig/action.yml").exists() else ""
    if "sha256sum --check" not in zig_action:
        err("zig-pin", ".github/actions/setup-zig/action.yml must verify the tarball with `sha256sum --check`")

    for name, job in jobs.items():
        for s in steps_of(job):
            u = s.get("uses", "") if isinstance(s, dict) else ""
            w = (s.get("with") or {}) if isinstance(s, dict) else {}
            key = str(w.get("key", "")) + str(w.get("shared-key", ""))
            if u.startswith("Swatinem/rust-cache@"):
                err("cache-key", f"{rel}: job {name}: use {CACHE_ACTION}, whose key a new test target does not change")
            if u == CACHE_ACTION:
                if str(w.get("save-if")) not in (SAVE_IF_MAIN, "false", "False"):
                    err("cache-save", f"{rel}: job {name}: rust-cache needs `save-if: {SAVE_IF_MAIN}` (or \"false\"), found {w.get('save-if')!r}")
                if "GHOSTTY_VT_VERSION" not in key:
                    err("cache-key", f"{rel}: job {name}: rust-cache key must include env.GHOSTTY_VT_VERSION")
                if not runs_on(job).startswith("windows") and "ZIG_VERSION" not in key:
                    err("cache-key", f"{rel}: job {name}: rust-cache key must include env.ZIG_VERSION")
            if u == "./.github/actions/setup-zig":
                w = s.get("with") or {}
                if "ZIG_VERSION" not in str(w.get("version")) or "ZIG_SHA256" not in str(w.get("sha256")):
                    err("zig-pin", f"{rel}: job {name}: setup-zig must take env.ZIG_VERSION and env.ZIG_SHA256")
            if u == "./.github/actions/cargo-tools":
                crates = str((s.get("with") or {}).get("crates", ""))
                for crate, var in (("cargo-nextest", "NEXTEST_VERSION"), ("cargo-mutants", "CARGO_MUTANTS_VERSION")):
                    for m in re.finditer(rf"{crate}@=(\S+)", crates):
                        if m.group(1) != pins.get(var):
                            err("tool-pins", f"{rel}: job {name}: {crate}@={m.group(1)} != justfile {var} {pins.get(var)}")


def check_ci_yml(rel: str, text: str, doc, pins: dict) -> None:
    jobs = doc.get("jobs") or {}
    expect = {
        "deny": "ubuntu-24.04",
        "changes": "ubuntu-24.04",
        "linux": "ubuntu-24.04",
        "smoke-2204": "ubuntu-24.04",
        "windows": "windows-2025",
        "release-windows": "windows-2025",
        "mutants-pr": "ubuntu-24.04",
        "mutants-pr-checks": "ubuntu-24.04",
        "mutants-pr-plan": "ubuntu-24.04",
        "mutants-pr-shard": "ubuntu-24.04",
        "lint-linux": "ubuntu-24.04",
        "release-linux": "ubuntu-24.04",
        "musl-linux": "ubuntu-24.04",
        "int-e2e-linux": "ubuntu-24.04",
        "int-e2e-windows": "windows-2025",
        "dogfood-linux": "ubuntu-24.04",
        "dogfood-windows": "windows-2025",
        "test-policy": "ubuntu-24.04",
        "ui-linux": "ubuntu-24.04",
        "ui-windows": "windows-2025",
    }
    for name, runner in expect.items():
        if name not in jobs:
            err("ci-jobs", f"{rel}: job `{name}` is missing")
        elif runs_on(jobs[name]) != runner:
            err("ci-jobs", f"{rel}: job `{name}` must run on {runner}, not {runs_on(jobs[name])}")
    linux_image = container_of(jobs.get("linux", {}))
    m = CI_IMAGE.match(linux_image) if isinstance(linux_image, str) else None
    if not m:
        err("ci-jobs", f"{rel}: job `linux` needs `container.image: ghcr.io/<owner>/<repo>/ci-linux@sha256:<64 hex>`, found {linux_image!r}")
    for name in ("lint-linux", "release-linux", "musl-linux", "int-e2e-linux", "dogfood-linux", "ui-linux"):
        if name in jobs and container_of(jobs[name]) != linux_image:
            err("ci-jobs", f"{rel}: job `{name}` must run in linux's image {linux_image!r}, found {container_of(jobs[name])!r}")
    smoke_image = container_of(jobs.get("smoke-2204", {}))
    sm = SMOKE_IMAGE.match(smoke_image) if isinstance(smoke_image, str) else None
    if not sm or (m and sm.group(1) != m.group(1)):
        err("ci-jobs", f"{rel}: job `smoke-2204` needs `container.image: <linux's repository>/ci-linux-smoke@sha256:<64 hex>`, found {smoke_image!r}")
    for name in ("linux", "smoke-2204"):
        if name in jobs and not re.search(r"^\s*ci/image-inputs\.sh --check\s*$", job_runs(jobs[name]), re.M):
            err("ci-image", f"{rel}: job `{name}` must run `ci/image-inputs.sh --check` (the pinned image matches ci/images/linux/)")

    check_toolchain_pins(rel, doc, pins)
    for name in ("linux", "lint-linux", "release-linux", "musl-linux", "mutants-pr-checks", "mutants-pr-shard"):
        job = jobs.get(name, {})
        if not any(isinstance(s, dict) and s.get("uses") == "./.github/actions/setup-zig" for s in steps_of(job)):
            err("zig-pin", f"{rel}: job `{name}` must set up Zig")

    def runs(job_name: str) -> str:
        return "\n".join(str(s.get("run", "")) for s in steps_of(jobs.get(job_name, {})) if isinstance(s, dict))

    if not re.search(r"^\s*just boundary-check\s*$", runs("test-policy"), re.M):
        err("boundary-and-lint", f"{rel}: job `test-policy` must run `just boundary-check`")
    if not re.search(r"^\s*just ci-lint\s*$", runs("deny"), re.M):
        err("boundary-and-lint", f"{rel}: job `deny` must run `just ci-lint`")

    check_m0_checks(rel, jobs)

    check_e2e_pr_shape(rel, jobs)
    check_dogfood(rel, jobs)

    check_ui_suite(rel, jobs)

    check_changes_gate(rel, jobs)

    # ci-passed: the single required check lists every other job, so a new job cannot be forgotten.
    gate = jobs.get("ci-passed")
    if gate is None:
        err("ci-passed", f"{rel}: job `ci-passed` is missing")
    else:
        listed = gate.get("needs")
        listed = [listed] if isinstance(listed, str) else list(listed or [])
        for name in jobs:
            if name != "ci-passed" and name not in listed:
                err("ci-passed", f"{rel}: job `{name}` is not in `ci-passed.needs`")
        for name in listed:
            if name not in jobs:
                err("ci-passed", f"{rel}: `ci-passed.needs` names `{name}`, which is not a job")
        if "always()" not in str(gate.get("if", "")):
            err("ci-passed", f"{rel}: `ci-passed` needs `if: always()` (a failed need would otherwise skip it and pass the ruleset)")

    # mutants-pr-shape (AC-BUILD-22)
    on = doc.get("on", doc.get(True)) or {}
    pr = on.get("pull_request") if isinstance(on, dict) else None
    if isinstance(on, dict) and "pull_request" not in on:
        err("mutants-pr-shape", f"{rel}: the workflow must trigger on pull_request")
    if isinstance(pr, dict) and ("paths" in pr or "paths-ignore" in pr):
        err("mutants-pr-shape", f"{rel}: pull_request must not filter on paths (ci/affected.py decides what runs)")
    if not isinstance(pr, dict) or not {"opened", "synchronize", "reopened", "ready_for_review"} <= set(pr.get("types") or []):
        err("changes-gate", f"{rel}: pull_request must also run on `ready_for_review` (the full run of a draft that becomes ready)")
    check_mutants_pr(rel, jobs)


def needs_list(job: dict) -> list:
    n = job.get("needs")
    return [n] if isinstance(n, str) else list(n or [])


def check_changes_gate(rel: str, jobs: dict) -> None:
    """changes-gate (#9, DECISIONS 2026-12-25): what runs is ci/affected.py's decision, and ci-passed knows it."""
    rule = "changes-gate"
    changes = jobs.get("changes")
    if changes is None:
        err(rule, f"{rel}: job `changes` is missing")
        return
    runs = job_runs(changes)
    if 'python3 ci/affected.py ci HEAD^1 HEAD --event "$EVENT" --draft "$DRAFT"' not in runs:
        err(rule, f"{rel}: job `changes` must run `python3 ci/affected.py ci HEAD^1 HEAD --event \"$EVENT\" --draft \"$DRAFT\"`")
    if "ci/affected.py --selftest" not in runs:
        err(rule, f"{rel}: job `changes` must run `ci/affected.py --selftest`")
    if "github.event.pull_request.draft" not in json.dumps(changes.get("steps")):
        err(rule, f"{rel}: job `changes` must take DRAFT from `github.event.pull_request.draft`")
    for output in sorted(set(JOB_GATES.values()) | {"int", "e2e"}):
        if f"steps.changes.outputs.{output}" not in str((changes.get("outputs") or {}).get(output)):
            err(rule, f"{rel}: job `changes` must export `{output}` from its `changes` step")
    for name, job in jobs.items():
        cond, output = str(job.get("if", "")).strip(), JOB_GATES.get(name)
        if output is None:
            if name != "test-policy" and "needs.changes" in cond:
                err(rule, f"{rel}: job `{name}` is gated on `changes` but not in JOB_GATES of ci/ci-lint.py")
            continue
        # The mutation gate judges its shards also when one failed.
        want = ("always() && " if name == "mutants-pr" else "") + f"needs.changes.outputs.{output} == 'true'"
        if cond != want:
            err(rule, f"{rel}: job `{name}` must be gated with exactly `if: {want}`")
        if "changes" not in needs_list(job):
            err(rule, f"{rel}: job `{name}` tests `needs.changes.outputs` but does not need `changes`")
    wsl_job = jobs.get("e2e-wsl", {})
    wruns = job_runs(wsl_job)
    if runs_on(wsl_job) != "windows-2025" or not re.search(r"ci/wsl/setup\.ps1 .*-Version 1\b", wruns):
        err(rule, f"{rel}: e2e-wsl must run on windows-2025 and import WSL1 distros (`ci/wsl/setup.ps1 … -Version 1`)")
    if "ci/run-archived.sh test-bins e2e-wsl" not in wruns or "--wsl2" in wruns:
        err(rule, f"{rel}: e2e-wsl must run `ci/run-archived.sh test-bins e2e-wsl` (the WSL1 tests, never --wsl2)")
    policy = jobs.get("test-policy", {})
    pif = str(policy.get("if", ""))
    if "changes" not in needs_list(policy) or "!cancelled()" not in pif or "needs.changes.result == 'success'" not in pif:
        err(rule, f"{rel}: test-policy must need `changes` and run under `!cancelled() && needs.changes.result == 'success'`")
    gate = jobs.get("ci-passed", {})
    step = next((s for s in steps_of(gate) if isinstance(s, dict) and "GATES" in (s.get("env") or {})), {})
    pairs = str((step.get("env") or {}).get("GATES", "")).split()
    if sorted(pairs) != sorted(f"{job}={output}" for job, output in JOB_GATES.items()):
        err(rule, f"{rel}: ci-passed GATES must be the pairs of JOB_GATES in ci/ci-lint.py, found {pairs}")
    if "ci/ci-passed.sh" not in str(step.get("run", "")) or "toJSON(needs)" not in str((step.get("env") or {}).get("NEEDS")):
        err(rule, f"{rel}: ci-passed must judge `toJSON(needs)` with ci/ci-passed.sh")
    if "ci/ci-passed.sh --selftest" not in job_runs(gate):
        err(rule, f"{rel}: ci-passed must run `ci/ci-passed.sh --selftest`")
    if gate.get("name") != CI_PASSED_NAME:
        err(rule, f"{rel}: ci-passed must be called `{CI_PASSED_NAME}`: a draft's partial run and a dispatch without the mutation gate must not satisfy the ruleset")


def check_mutants_pr(rel: str, jobs: dict) -> None:
    """mutants-pr-shape (AC-BUILD-22): the sharded PR gate is mutants-pr-checks, mutants-pr-plan, mutants-pr-shard and mutants-pr."""
    rule = "mutants-pr-shape"
    names = ("mutants-pr-checks", "mutants-pr-plan", "mutants-pr-shard", "mutants-pr")
    for name in names:
        job = jobs.get(name)
        if job is None:
            err(rule, f"{rel}: job `{name}` is missing")
            continue
        if "continue-on-error" in job:
            err(rule, f"{rel}: {name} must not set continue-on-error")
    if any(n not in jobs for n in names):
        return

    def needs_of(job: dict) -> list:
        n = job.get("needs")
        return [n] if isinstance(n, str) else list(n or [])

    def checkout_depth(job: dict):
        co = [s for s in steps_of(job) if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/checkout@")]
        return str((co[0].get("with") or {}).get("fetch-depth")) if co else None

    checks, plan, shard, gate = (jobs[n] for n in names)
    for name in ("mutants-pr-checks", "mutants-pr-plan", "mutants-pr-shard"):
        if checkout_depth(jobs[name]) != "0":
            err(rule, f"{rel}: {name} must check out with fetch-depth: 0")

    for recipe in ("mutants-skips-check", "mutants-scope-check", "mutants-filter-check", "mutants-selftest"):
        if not re.search(rf"^\s*just\b[^\n]*\b{recipe}\b", job_runs(checks), re.M):
            err(rule, f"{rel}: mutants-pr-checks must run `just {recipe}` (M2.X2)")

    # plan: one diff against the PR's base commit, shared with every shard; the matrix comes from the mutant count.
    pruns = job_runs(plan)
    if not re.search(r'ci/mutants-critical-diff\.sh "\$BASE"\.\.\.HEAD', pruns) or "github.event.pull_request.base.sha" not in json.dumps(plan):
        err(rule, f"{rel}: mutants-pr-plan must diff against `github.event.pull_request.base.sha` (`ci/mutants-critical-diff.sh \"$BASE\"...HEAD`), not a moving ref")
    if not re.search(r"ci/mutants-pr-plan\.sh\b", pruns):
        err(rule, f"{rel}: mutants-pr-plan must run ci/mutants-pr-plan.sh")
    outs = plan.get("outputs") or {}
    if "steps.plan.outputs.matrix" not in str(outs.get("matrix")) or "steps.plan.outputs.shards" not in str(outs.get("shards")):
        err(rule, f"{rel}: mutants-pr-plan must export `matrix` and `shards` from its plan step")
    if "mutants-pr-diff" not in job_artifacts(plan, "upload"):
        err(rule, f"{rel}: mutants-pr-plan must upload the diff as `mutants-pr-diff`")

    # shard: every shard runs the same arguments over the same diff; --shard k/n with n = the planned count.
    if "mutants-pr-plan" not in needs_of(shard):
        err(rule, f"{rel}: mutants-pr-shard must need mutants-pr-plan")
    strategy = shard.get("strategy") or {}
    if strategy.get("fail-fast") is not False:
        err(rule, f"{rel}: mutants-pr-shard needs `strategy.fail-fast: false` (every shard reports its missed mutants)")
    if "fromJSON(needs.mutants-pr-plan.outputs.matrix)" not in str((strategy.get("matrix") or {}).get("k")):
        err(rule, f"{rel}: mutants-pr-shard matrix `k` must be `fromJSON(needs.mutants-pr-plan.outputs.matrix)`")
    sruns = job_runs(shard)
    cmds = re.findall(r"ci/mutants-gate\.sh pr (.*)", sruns)
    want = r'"\$RUNNER_TEMP/diff/mutants-pr\.diff" --shard "\$\{\{ matrix\.k \}\}/\$SHARDS" --sharding round-robin --no-shuffle'
    if len(cmds) != 1 or not re.fullmatch(want, cmds[0].strip()):
        err(rule, f"{rel}: mutants-pr-shard must run `ci/mutants-gate.sh pr \"$RUNNER_TEMP/diff/mutants-pr.diff\" --shard \"${{{{ matrix.k }}}}/$SHARDS\" --sharding round-robin --no-shuffle`; found {cmds!r}")
    if "needs.mutants-pr-plan.outputs.shards" not in json.dumps(shard.get("steps")):
        err(rule, f"{rel}: mutants-pr-shard must take SHARDS from needs.mutants-pr-plan.outputs.shards")
    if "mutants-pr-diff" not in [(s.get("with") or {}).get("name") for s in steps_of(shard) if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/download-artifact@")]:
        err(rule, f"{rel}: mutants-pr-shard must download the `mutants-pr-diff` artifact")
    ups = [s for s in steps_of(shard) if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/upload-artifact@")]
    if not any((s.get("with") or {}).get("name") == "mutants-pr-shard-${{ matrix.k }}" and "always()" in str(s.get("if", "")) for s in ups):
        err(rule, f"{rel}: mutants-pr-shard must upload `mutants-pr-shard-${{{{ matrix.k }}}}` under `if: always()`")
    if int(str(shard.get("timeout-minutes", 0)) or 0) > 60:
        err(rule, f"{rel}: mutants-pr-shard timeout-minutes must be at most 60 (the plan sizes shards to fit)")

    # gate: any missed mutant, and any mutants job that did not succeed, fails it; ci-passed needs it.
    gneeds = needs_of(gate)
    for n in ("mutants-pr-checks", "mutants-pr-plan", "mutants-pr-shard"):
        if n not in gneeds:
            err(rule, f"{rel}: mutants-pr (the gate) must need {n}")
    if "always()" not in str(gate.get("if", "")):
        err(rule, f"{rel}: mutants-pr needs `if: always() && ...` (it must judge a failed shard, not be skipped by it)")
    gruns = job_runs(gate)
    if not re.search(r"ci/mutants-pr-merge\.sh\b", gruns):
        err(rule, f"{rel}: mutants-pr must run ci/mutants-pr-merge.sh")
    if "toJSON(needs)" not in json.dumps(gate.get("steps")) or "!= success" not in gruns:
        err(rule, f"{rel}: mutants-pr must fail when a needed job's result is not success (`toJSON(needs)`)")
    if "mutants-pr-shard-*" not in [(s.get("with") or {}).get("pattern") for s in steps_of(gate) if isinstance(s, dict)]:
        err(rule, f"{rel}: mutants-pr must download `pattern: mutants-pr-shard-*`")


def check_m0_checks(rel: str, jobs: dict) -> None:
    """M0.B4 fetch-selftest, M0.B5a/B5b bindings freshness, M0.B7 licenses-check."""
    rule = "m0-checks"

    def step_index(job: dict, pattern: str):
        for i, s in enumerate(steps_of(job)):
            if isinstance(s, dict) and re.search(pattern, str(s.get("run", "")), re.M):
                return i
        return None

    for job_name, recipes in (("lint-linux", ("fetch-selftest", "bindings-check")), ("windows", ("fetch-selftest",)), ("deny", ("licenses-check",))):
        job = jobs.get(job_name)
        if job is None:
            continue
        fetch = step_index(job, r"^\s*just fetch\s*$")
        for recipe in recipes:
            at = step_index(job, rf"^\s*just {re.escape(recipe)}\s*$")
            if at is None:
                err(rule, f"{rel}: job `{job_name}` must run `just {recipe}`")
            elif recipe != "licenses-check" and (fetch is None or at < fetch):
                err(rule, f"{rel}: job `{job_name}` must run `just {recipe}` after `just fetch`")
    lint = jobs.get("lint-linux", {})
    install = step_index(lint, r"^\s*just install-bindgen\s*$")
    check = step_index(lint, r"^\s*just bindings-check\s*$")
    if install is None or (check is not None and check < install):
        err(rule, f"{rel}: job `lint-linux` must run `just install-bindgen` before `just bindings-check`")


def check_ui_suite(rel: str, jobs: dict) -> None:
    """M1.U0: the UI suite's jobs (ui/TEST-PLAN.md §7) and the backend each one asserts."""
    rule = "ui-suite"
    linux_container = container_of(jobs.get("linux", {}))
    for name, recipe, budget, env in (
        ("ui-linux", "just ui-soft-vk", "ci/budget.sh ui-linux 600 ", {}),
        ("ui-windows", "ci/run-archived.sh test-bins ui-test", "ci/budget.sh windows 900 ", {"ZOOKEEPR_TEST_UI_BACKEND": "no-gpu"}),
    ):
        job = jobs.get(name)
        if job is None:
            continue
        steps = [s for s in steps_of(job) if isinstance(s, dict)]
        runs = [s for s in steps if re.search(rf"^\s*{re.escape(recipe)}\s*$", str(s.get("run", "")), re.M)]
        if not runs:
            err(rule, f"{rel}: job `{name}` must run `{recipe}`")
        for key, value in env.items():
            if runs and str((runs[0].get("env") or {}).get(key)) != value:
                err(rule, f"{rel}: job `{name}` must run `{recipe}` with `{key}: {value}` (the backend it asserts)")
        if budget not in job_runs(job):
            err(rule, f"{rel}: job `{name}` must end with `{budget}…` (runtime budget)")
        uploads = [
            s for s in steps
            if str(s.get("uses", "")).startswith("actions/upload-artifact@")
            and str((s.get("with") or {}).get("path")) == "target/ui-report"
        ]
        if not uploads or "failure()" not in str(uploads[0].get("if", "")):
            err(rule, f"{rel}: job `{name}` must upload target/ui-report on failure")
    if "ui-linux" in jobs and container_of(jobs["ui-linux"]) != linux_container:
        err(rule, f"{rel}: job `ui-linux` must use linux's container, found {container_of(jobs['ui-linux'])!r}")


def container_of(job: dict):
    c = job.get("container")
    return c.get("image") if isinstance(c, dict) else c


def job_runs(job: dict) -> str:
    return "\n".join(str(s.get("run", "")) for s in steps_of(job) if isinstance(s, dict))


def job_artifacts(job: dict, action: str) -> list:
    """`name:` of every `actions/<action>-artifact` step."""
    return [
        (s.get("with") or {}).get("name")
        for s in steps_of(job)
        if isinstance(s, dict) and str(s.get("uses", "")).startswith(f"actions/{action}-artifact@")
    ]


def check_dogfood(rel: str, jobs: dict) -> None:
    """dogfood: the canary of docs/dogfooding.md runs over each build job's bundle, and test-policy runs its env test."""
    rule = "dogfood"
    for name, build, bundle, as_user in (
        ("dogfood-linux", "linux", "test-bins-linux", "ci/as-user.sh zk "),
        ("dogfood-windows", "windows", "test-bins-windows", ""),
    ):
        job = jobs.get(name)
        if job is None:
            continue
        needs = job.get("needs")
        if build not in ([needs] if isinstance(needs, str) else list(needs or [])):
            err(rule, f"{rel}: job `{name}` must `needs: {build}` (it runs that job's bundle)")
        if bundle not in job_artifacts(job, "download"):
            err(rule, f"{rel}: job `{name}` must download the `{bundle}` artifact")
        want = f"{as_user}ci/run-archived.sh test-bins dogfood-check"
        if not re.search(rf"^\s*{re.escape(want)}\s*$", job_runs(job), re.M):
            err(rule, f"{rel}: job `{name}` must run `{want}`")
    policy = jobs.get("test-policy")
    if policy is not None and not re.search(r"^\s*bash ci/tests/dogfood_env\.sh\s*$", job_runs(policy), re.M):
        err(rule, f"{rel}: job `test-policy` must run `bash ci/tests/dogfood_env.sh`")


def check_e2e_pr_shape(rel: str, jobs: dict) -> None:
    """AC-BUILD-10: the D18b PR jobs and the bundles they share."""
    rule = "e2e-pr-shape"

    def needs(job: dict) -> list:
        n = job.get("needs")
        return [n] if isinstance(n, str) else list(n or [])

    for name, os_name, bundle, budget in (
        ("linux", "linux", "test-bins-linux", None),
        ("windows", "windows", "test-bins-windows", None),
    ):
        job = jobs.get(name)
        if job is None:
            continue
        runs = job_runs(job)
        # The unit tier out of the archive just built, and the doctests with the archive's build: nothing builds twice.
        for cmd in ("ci/run-archived.sh test-bins test-unit", "just e2e-build", "ci/nextest-archive.sh", "just test-doc"):
            if not re.search(rf"^\s*{re.escape(cmd)}(\s|$)", runs, re.M):
                err(rule, f"{rel}: job `{name}` must run `{cmd}`")
        if bundle not in job_artifacts(job, "upload"):
            err(rule, f"{rel}: job `{name}` must upload the `{bundle}` artifact")
        cache = [s for s in steps_of(job) if isinstance(s, dict) and s.get("uses") == CACHE_ACTION]
        cache_id = cache[0].get("id") if cache else None
        if not cache_id or f"steps.{cache_id}.outputs.cache-hit" not in str((job.get("outputs") or {}).get("warm", "")):
            err(rule, f"{rel}: job `{name}` must export `outputs.warm` from its rust-cache step's `cache-hit`")

    linux_container = container_of(jobs.get("linux", {}))
    for name, build, bundle, limit, linux in (
        ("int-e2e-linux", "linux", "test-bins-linux", 600, True),
        ("int-e2e-windows", "windows", "test-bins-windows", 900, False),
    ):
        job = jobs.get(name)
        if job is None:
            continue
        if build not in needs(job):
            err(rule, f"{rel}: job `{name}` must `needs: {build}` (it runs that job's bundle)")
        if bundle not in job_artifacts(job, "download"):
            err(rule, f"{rel}: job `{name}` must download the `{bundle}` artifact")
        # The Linux job is a root container: the suites run as `zk` (permission tests mean nothing as root).
        as_user = "ci/as-user.sh zk " if linux else ""
        steps = [s for s in steps_of(job) if isinstance(s, dict)]
        # A draft's selection reaches the Linux suites (`all` on a full run); Windows runs all of them or none.
        for recipe in ('test-int "$INT"', 'e2e --tier fast "$E2E"') if linux else ("test-int", "e2e --tier fast"):
            want = f"{as_user}ci/run-archived.sh test-bins {recipe}"
            found = [s for s in steps if re.search(rf"^\s*{re.escape(want)}\s*$", str(s.get("run", "")), re.M)]
            if not found:
                err(rule, f"{rel}: job `{name}` must run `{want}`")
            elif not recipe.startswith("test-int") and "!cancelled()" not in str(found[0].get("if", "")):
                err(rule, f"{rel}: job `{name}` must run `{recipe}` under `if: ${{{{ !cancelled() }}}}` (it runs when the int suites fail)")
        if not re.search(rf"ci/budget\.sh {build} {limit} \"\$\{{\{{ needs\.{build}\.outputs\.warm \}}\}}\"", job_runs(job)):
            err(rule, f"{rel}: job `{name}` must run `ci/budget.sh {build} {limit} \"${{{{ needs.{build}.outputs.warm }}}}\"` (runtime budget)")
        if "strategy" in job:
            err(rule, f"{rel}: job `{name}` must not be sharded (its suites take seconds; setup dominates)")
        if linux and container_of(job) != linux_container:
            err(rule, f"{rel}: job `{name}` must use linux's image, found {container_of(job)!r}")

    for name in ("linux", "lint-linux", "release-linux", "musl-linux"):
        if name in jobs and not re.search(r"ci/budget\.sh linux 600 ", job_runs(jobs[name])):
            err(rule, f"{rel}: job `{name}` must end with `ci/budget.sh linux 600 …` (runtime budget)")
    for name in ("smoke-2204", "test-policy"):
        if name in jobs:
            for build in ("release-linux", "musl-linux"):
                if build not in needs(jobs[name]):
                    err(rule, f"{rel}: job `{name}` must `needs: {build}` (it inspects the binaries that job builds)")
            if not re.search(r"ci/budget\.sh linux 600 ", job_runs(jobs[name])):
                err(rule, f"{rel}: job `{name}` must end with `ci/budget.sh linux 600 …` (runtime budget)")

    policy = jobs.get("test-policy")
    if policy is not None:
        runs = job_runs(policy)
        for cmd in ("python3 ci/test-policy.py", "just boundary-check", "just no-test-hooks"):
            if not re.search(rf"^\s*(?:\S+ )?{re.escape(cmd)}(\s|$)", runs, re.M):
                err(rule, f"{rel}: job `test-policy` must run `{cmd}`")

    for name, job in jobs.items():
        if "self-hosted" in runs_on(job):
            err(rule, f"{rel}: job `{name}` names a self-hosted runner (only schedule/dispatch workflows may)")

    check_ci_image(linux_container)


def check_ci_image(linux_image) -> None:
    """ci-image: the Dockerfile, its publishing workflow and the images ci.yml pins."""
    rule = "ci-image"
    dockerfile = ROOT / "ci/images/linux/Dockerfile"
    if not dockerfile.exists():
        err(rule, "ci/images/linux/Dockerfile does not exist")
    else:
        text = dockerfile.read_text()
        m = re.search(r"^FROM\s+(\S+)", text, re.M)
        if not m or not CONTAINER.match(m.group(1)):
            err(rule, f"ci/images/linux/Dockerfile: first FROM {m.group(1) if m else None!r} is not `ubuntu:22.04@sha256:<64 hex>`")
        if "provision-linux.sh" not in text:
            err(rule, "ci/images/linux/Dockerfile must install its packages with ci/provision-linux.sh")
        for target in ("ci", "smoke"):
            if not re.search(rf"^FROM\s+\S+\s+AS\s+{target}\s*$", text, re.M):
                err(rule, f"ci/images/linux/Dockerfile has no `{target}` target")
    for path in ("ci/provision-linux.sh", "ci/apt-packages.txt", "ci/images/linux/packages.txt", "ci/runtime-packages.txt", "ci/image-inputs.sh"):
        if not (ROOT / path).exists():
            err(rule, f"{path} does not exist")
    wf = ROOT / ".github/workflows/ci-image.yml"
    if not wf.exists():
        err(rule, ".github/workflows/ci-image.yml does not exist")
        return
    doc = load_yaml(wf) or {}
    publish = [j for j in (doc.get("jobs") or {}).values() if (j.get("permissions") or {}).get("packages") == "write"]
    if len(publish) != 1:
        err(rule, "ci-image.yml needs exactly one job with `permissions: packages: write`")
        return
    runs = job_runs(publish[0])
    if "-f ci/images/linux/Dockerfile" not in runs or "ci/image-inputs.sh" not in runs:
        err(rule, "ci-image.yml must build `-f ci/images/linux/Dockerfile` with the ci/image-inputs.sh hash")
    for target in ("ci", "smoke"):
        if not re.search(rf"for target in [^\n]*\b{target}\b", runs):
            err(rule, f"ci-image.yml must build and push the `{target}` target")
    if "ghcr.io/${GITHUB_REPOSITORY,,}" not in runs:
        err(rule, "ci-image.yml must push to ghcr.io/${GITHUB_REPOSITORY,,} (the repository ci.yml's images name)")
    on = doc.get("on", doc.get(True)) or {}
    paths = set(((on.get("push") or {}) if isinstance(on, dict) else {}).get("paths") or [])
    im = re.search(r"^files=\(([^)]*)\)", (ROOT / "ci/image-inputs.sh").read_text(), re.M) if (ROOT / "ci/image-inputs.sh").exists() else None
    for path in (im.group(1).split() if im else []) + ["ci/image-inputs.sh"]:
        if path not in paths:
            err(rule, f"ci-image.yml must publish on a push that changes {path} (an image input)")


def check_mutants_weekly(rel: str, doc, pins: dict) -> None:
    """mutants-weekly-shape (AC-BUILD-25, M2.X2)."""
    rule = "mutants-weekly-shape"
    jobs = doc.get("jobs") or {}
    check_toolchain_pins(rel, doc, pins)

    on = doc.get("on", doc.get(True)) or {}
    if not isinstance(on, dict) or set(on) != {"schedule", "workflow_dispatch"}:
        err(rule, f"{rel}: triggers must be exactly `schedule` and `workflow_dispatch`, found {sorted(on) if isinstance(on, dict) else on!r}")
    elif not any(isinstance(e, dict) and e.get("cron") for e in (on.get("schedule") or [])):
        err(rule, f"{rel}: `schedule` needs a cron entry")

    for name in ("shard", "report", "mutants-canary"):
        if name not in jobs:
            err(rule, f"{rel}: job `{name}` is missing")
        elif runs_on(jobs[name]) != "ubuntu-24.04":
            err(rule, f"{rel}: job `{name}` must run on ubuntu-24.04, not {runs_on(jobs[name])}")

    shard = jobs.get("shard", {})
    strategy = shard.get("strategy") or {}
    ks = (strategy.get("matrix") or {}).get("k")
    if strategy.get("fail-fast") is not False:
        err(rule, f"{rel}: shard needs `strategy.fail-fast: false` (one red shard must not hide the others)")
    if not isinstance(ks, list) or not ks or ks != list(range(len(ks))):
        err(rule, f"{rel}: shard matrix `k` must be 0..N-1, found {ks!r}")
        ks = None
    n = len(ks) if ks else None
    runs = job_runs(shard)
    shard_cmds = re.findall(r"ci/mutants-gate\.sh shard(.*)", runs)
    want = f' --shard ${{{{ matrix.k }}}}/{n} --part "$PART"'
    if len(shard_cmds) != 1 or (n is not None and shard_cmds[0].rstrip() != want):
        err(rule, f"{rel}: shard must run exactly `ci/mutants-gate.sh shard{want}` (denominator = matrix size, same arguments in every shard); found {shard_cmds!r}")
    if "needs.plan.outputs.part" not in json.dumps(shard) or "part=" not in job_runs(jobs.get("plan", {})):
        err(rule, f"{rel}: every shard must take PART from the one output `part` of job `plan`")
    uploads = [s for s in steps_of(shard) if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/upload-artifact@")]
    if len(uploads) != 1:
        err(rule, f"{rel}: shard must upload exactly one artifact")
    else:
        up = uploads[0]
        w = up.get("with") or {}
        if w.get("name") != "mutants-shard-${{ matrix.k }}" or w.get("path") != "mutants.out":
            err(rule, f"{rel}: shard must upload `mutants.out` as `mutants-shard-${{{{ matrix.k }}}}`, found {w.get('name')!r} / {w.get('path')!r}")
        if "always()" not in str(up.get("if", "")):
            err(rule, f"{rel}: the shard upload needs `if: always()` (a red shard still publishes its results)")

    report = jobs.get("report", {})
    needs = report.get("needs")
    needs = [needs] if isinstance(needs, str) else list(needs or [])
    if "shard" not in needs:
        err(rule, f"{rel}: report must need `shard`")
    if "always()" not in str(report.get("if", "")):
        err(rule, f"{rel}: report needs `if: always()` (it judges whatever the shards published)")
    rruns = job_runs(report)
    if not re.search(r"ci/mutants-report\.sh\b", rruns):
        err(rule, f"{rel}: report must run ci/mutants-report.sh (the only place the 90 % threshold lives)")
    if not re.search(r"report\.md.*GITHUB_STEP_SUMMARY", rruns):
        err(rule, f"{rel}: report must append report.md to $GITHUB_STEP_SUMMARY")
    if "needs.shard.result" not in json.dumps(report):
        err(rule, f"{rel}: report must fail when `needs.shard.result` is not success")
    if "mutants-shard-*" not in [(s.get("with") or {}).get("pattern") for s in steps_of(report) if isinstance(s, dict)]:
        err(rule, f"{rel}: report must download the artifacts with `pattern: mutants-shard-*`")
    ups = [s for s in steps_of(report) if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/upload-artifact@")]
    if not any((s.get("with") or {}).get("name") == "mutants-report" and "always()" in str(s.get("if", "")) for s in ups):
        err(rule, f"{rel}: report must upload `mutants-report` under `if: always()`")

    canary = job_runs(jobs.get("mutants-canary", {}))
    for recipe in ("mutants-selftest", "mutants-canary"):
        if not re.search(rf"^\s*just {recipe}\s*$", canary, re.M):
            err(rule, f"{rel}: job `mutants-canary` must run `just {recipe}`")


def check_nextest() -> None:
    p = ROOT / ".config/nextest.toml"
    if not p.exists():
        return
    for i, line in enumerate(p.read_text().splitlines(), 1):
        m = re.match(r"\s*retries\s*=\s*(.+?)\s*(#.*)?$", line)
        if m and m.group(1) != "0":
            err("no-retries", f".config/nextest.toml:{i}: retries = {m.group(1)} (must be 0)")


def run_actionlint(files: list) -> None:
    exe = shutil.which("actionlint")
    required = os.environ.get("CI_LINT_REQUIRE_ACTIONLINT") == "1"
    if not exe:
        if required:
            err("yaml-parses", "actionlint is required here (CI_LINT_REQUIRE_ACTIONLINT=1) but not installed "
                "(https://github.com/rhysd/actionlint, the version ci.yml's deny job pins)")
        else:
            print("ci-lint: actionlint not installed, skipping its checks", file=sys.stderr)
        return
    # actionlint silently skips the shellcheck pass of `run:` scripts when shellcheck is missing (SC2012 and
    # SC2086 then failed only in CI, docs/RULES.md `workflow-shape`).
    if required and not shutil.which("shellcheck"):
        err("yaml-parses", "shellcheck is required with actionlint (CI_LINT_REQUIRE_ACTIONLINT=1) but not installed")
    r = subprocess.run([exe, "-no-color", *map(str, files)], capture_output=True, text=True, cwd=ROOT)
    if r.returncode != 0:
        for line in (r.stdout + r.stderr).strip().splitlines():
            err("yaml-parses", f"actionlint: {line}")


def main() -> int:
    pins = justfile_pins()
    recipes = justfile_recipes()
    workflows = sorted((ROOT / ".github/workflows").glob("*.yml"))
    ci_doc = None
    actions = sorted((ROOT / ".github/actions").glob("*/action.yml"))
    if not (ROOT / ".github/workflows/ci.yml").exists():
        err("ci-jobs", ".github/workflows/ci.yml does not exist")
    if not (ROOT / ".github/workflows/mutants-weekly.yml").exists():
        err("mutants-weekly-shape", ".github/workflows/mutants-weekly.yml does not exist")
    for path in workflows:
        rel = str(path.relative_to(ROOT))
        text = path.read_text()
        doc = load_yaml(path)
        if doc is None:
            continue
        check_workflow_generic(rel, text, doc, recipes)
        if path.name == "ci.yml":
            check_ci_yml(rel, text, doc, pins)
            ci_doc = doc
        if path.name == "mutants-weekly.yml":
            check_mutants_weekly(rel, doc, pins)
        if path.name in ("mutants-weekly.yml", "e2e-nightly.yml"):
            check_scheduled(rel, doc)
    for path in actions:
        doc = load_yaml(path)
        if doc is not None:
            check_uses(str(path.relative_to(ROOT)), doc)
            check_continue_on_error(str(path.relative_to(ROOT)), doc)
    check_nextest()
    __import__("ci_lint_nightly").check(sys.modules[__name__], pins)  # e2e-nightly-shape, test-weekly-shape (M2.B1)
    __import__("ci_lint_release").check(sys.modules[__name__], pins, ci_doc)  # smoke-packages, release-shape, ui-smoke
    __import__("ci_lint_caps").check(sys.modules[__name__])  # test-caps
    jf = (ROOT / "justfile").read_text()
    if re.search(r"--retries\b", jf):
        err("no-retries", "justfile passes --retries")
    run_actionlint(workflows)
    for e in errors:
        print(e, file=sys.stderr)
    if errors:
        print(f"ci-lint: {len(errors)} problem(s)", file=sys.stderr)
        return 1
    print(f"ci-lint: ok ({len(workflows)} workflows, {len(actions)} actions)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
