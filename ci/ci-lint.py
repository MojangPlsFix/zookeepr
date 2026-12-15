#!/usr/bin/env python3
"""Workflow-shape lints (`just ci-lint`; ROADMAP M0.B6, AC-BUILD-10, AC-BUILD-22 job shape).

Checks .github/workflows/*.yml and .github/actions/*/action.yml. Later tasks extend RULES (M2.B1: e2e-nightly-shape,
M2.X2: mutants-nightly-shape, M5.B6: e2e-gate, M5.X6: release-mutation-gate). Every violation prints `ci-lint: <rule>: <message>`.
Needs python3 and `yq` (mikefarah, preinstalled on GitHub runners) to read YAML; runs `actionlint` when installed
(CI_LINT_REQUIRE_ACTIONLINT=1 makes a missing actionlint an error).

Rules:
  yaml-parses            every workflow and action file parses (and passes actionlint when available)
  pinned-actions         every `uses:` is owner/repo[/path]@<40 hex> (local ./ paths and digest-pinned docker:// excepted)
  no-continue-on-error   no workflow or action uses `continue-on-error` (M0.B5b removed the windows job's)
  no-22.04-runner        no job runs on ubuntu-22.04
  concurrency            every workflow cancels in-progress runs
  no-retries             no `--retries` flag, no nextest profile with retries > 0
  recipes-exist          every `just <recipe>` a workflow runs exists in the justfile
  ci-jobs                ci.yml defines deny, linux, smoke-2204, windows and mutants-pr on the documented runners, and the
                         linux and smoke-2204 containers are `ubuntu:22.04@sha256:<64 hex>`
  cache-key              every Swatinem/rust-cache key names the Zig and ghostty versions (windows: ghostty only) and
                         the workflow's GHOSTTY_VT_VERSION equals the justfile's
  zig-pin                ci.yml ZIG_VERSION/ZIG_SHA256 are set and the setup-zig action verifies the hash
  tool-pins              cargo-tools crates pin cargo-nextest and cargo-mutants to the justfile's versions
  mutants-pr-shape       pull_request only, no paths filter, fetch-depth 0, no continue-on-error, runs
                         `ci/mutants-gate.sh pr <(git diff origin/main...)` after `just mutants-skips-check`,
                         `mutants-scope-check`, `mutants-filter-check` and `mutants-selftest` (M2.X2)
  mutants-nightly-shape  (AC-BUILD-25, M2.X2) mutants-nightly.yml: `schedule` + `workflow_dispatch` only; job `shard`: ubuntu-24.04,
                         `fail-fast: false`, matrix `k` = 0..N-1, every shard runs `ci/mutants-gate.sh shard --shard k/N
                         --sharding round-robin --no-shuffle` with N = the matrix size and uploads `mutants.out` as
                         `mutants-shard-k` under `if: always()`; job `report`: `needs: shard`, `if: always()`, downloads
                         `mutants-shard-*`, runs ci/mutants-report.sh, appends report.md to the job summary, uploads
                         `mutants-report` under `if: always()`, and fails when the shard job did not succeed; job
                         `mutants-canary` runs `just mutants-selftest` and `just mutants-canary`; the toolchain pins follow
                         the same rules as ci.yml (cache-key, zig-pin, tool-pins)
  boundary-and-lint      lint-linux runs `just boundary-check`; deny runs `just ci-lint`
  e2e-pr-shape           (AC-BUILD-10, M1.B1) int-linux/e2e-linux: ubuntu-24.04, linux's pinned container, `shard: [1, 2]`,
                         `needs: linux`, the `test-bins-linux` bundle run through ci/run-archived.sh with
                         `--partition hash:<shard>/2` as user `zk` (ci/as-user.sh), `ci/budget.sh linux 600`; int-windows/e2e-windows: windows-2025,
                         `needs: windows`, `test-bins-windows`, `ci/budget.sh windows 900`; linux/windows run
                         `just test-unit`, `just e2e-build`, `ci/nextest-archive.sh`, upload that bundle and export
                         `warm` from the rust-cache step; lint-linux, doctest-linux, release-linux and musl-linux run beside linux, smoke-2204 and
                         test-policy need release-linux and musl-linux, and every Linux job ends with `ci/budget.sh linux 600`; test-policy: ubuntu-24.04, runs ci/test-policy.py,
                         `just boundary-check` and `just no-test-hooks`; no job in any workflow names a self-hosted runner
  ci-passed              the `ci-passed` job (the `main` ruleset's required check) has `if: always()` and lists every other ci.yml job in `needs`
  smoke-packages         smoke-2204 runs the static `zookeepr --version` before it installs ci/runtime-packages.txt
  ci-image               ci/images/linux/Dockerfile is `FROM` the digest of linux's container, ci/provision-linux.sh and the
                         package lists it reads exist, and the int/e2e Linux jobs run that script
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


def check_workflow_generic(rel: str, text: str, doc, recipes: set) -> None:
    check_uses(rel, doc)
    check_continue_on_error(rel, doc)
    conc = doc.get("concurrency")
    if not isinstance(conc, dict) or conc.get("cancel-in-progress") is not True:
        err("concurrency", f"{rel}: needs top-level `concurrency` with `cancel-in-progress: true`")
    for name, job in (doc.get("jobs") or {}).items():
        if "ubuntu-22.04" in runs_on(job):
            err("no-22.04-runner", f"{rel}: job {name} runs on ubuntu-22.04 (use ubuntu-24.04 and a pinned container)")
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
            key = str((s.get("with") or {}).get("key", "")) if isinstance(s, dict) else ""
            if u.startswith("Swatinem/rust-cache@"):
                if "GHOSTTY_VT_VERSION" not in key:
                    err("cache-key", f"{rel}: job {name}: rust-cache key must include env.GHOSTTY_VT_VERSION")
                if name != "windows" and "ZIG_VERSION" not in key:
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
        "linux": "ubuntu-24.04",
        "smoke-2204": "ubuntu-24.04",
        "windows": "windows-2025",
        "mutants-pr": "ubuntu-24.04",
        "lint-linux": "ubuntu-24.04",
        "doctest-linux": "ubuntu-24.04",
        "release-linux": "ubuntu-24.04",
        "musl-linux": "ubuntu-24.04",
        "int-linux": "ubuntu-24.04",
        "e2e-linux": "ubuntu-24.04",
        "int-windows": "windows-2025",
        "e2e-windows": "windows-2025",
        "test-policy": "ubuntu-24.04",
    }
    for name, runner in expect.items():
        if name not in jobs:
            err("ci-jobs", f"{rel}: job `{name}` is missing")
        elif runs_on(jobs[name]) != runner:
            err("ci-jobs", f"{rel}: job `{name}` must run on {runner}, not {runs_on(jobs[name])}")
    for name in ("linux", "lint-linux", "doctest-linux", "release-linux", "musl-linux", "smoke-2204", "int-linux", "e2e-linux"):
        c = jobs.get(name, {}).get("container")
        image = c.get("image") if isinstance(c, dict) else c
        if not isinstance(image, str) or not CONTAINER.match(image):
            err("ci-jobs", f"{rel}: job `{name}` needs `container: ubuntu:22.04@sha256:<64 hex>`, found {image!r}")

    check_toolchain_pins(rel, doc, pins)
    for name in ("linux", "lint-linux", "doctest-linux", "release-linux", "musl-linux", "smoke-2204", "mutants-pr"):
        job = jobs.get(name, {})
        if name != "smoke-2204" and not any(isinstance(s, dict) and s.get("uses") == "./.github/actions/setup-zig" for s in steps_of(job)):
            err("zig-pin", f"{rel}: job `{name}` must set up Zig")

    def runs(job_name: str) -> str:
        return "\n".join(str(s.get("run", "")) for s in steps_of(jobs.get(job_name, {})) if isinstance(s, dict))

    if not re.search(r"^\s*just boundary-check\s*$", runs("lint-linux"), re.M):
        err("boundary-and-lint", f"{rel}: job `lint-linux` must run `just boundary-check`")
    if not re.search(r"^\s*just ci-lint\s*$", runs("deny"), re.M):
        err("boundary-and-lint", f"{rel}: job `deny` must run `just ci-lint`")

    check_e2e_pr_shape(rel, jobs)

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
        err("mutants-pr-shape", f"{rel}: pull_request must not filter on paths (mutants-pr runs for every change)")
    mp = jobs.get("mutants-pr", {})
    if "pull_request" not in str(mp.get("if", "")):
        err("mutants-pr-shape", f"{rel}: mutants-pr needs `if: github.event_name == 'pull_request'`")
    if "continue-on-error" in mp:
        err("mutants-pr-shape", f"{rel}: mutants-pr must not set continue-on-error")
    checkout = [s for s in steps_of(mp) if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/checkout@")]
    if not checkout or str((checkout[0].get("with") or {}).get("fetch-depth")) != "0":
        err("mutants-pr-shape", f"{rel}: mutants-pr must check out with fetch-depth: 0")
    if not re.search(r"ci/mutants-gate\.sh pr <\(git diff origin/main\.\.\.\)", runs("mutants-pr")):
        err("mutants-pr-shape", f"{rel}: mutants-pr must run `ci/mutants-gate.sh pr <(git diff origin/main...)`")
    for recipe in ("mutants-skips-check", "mutants-scope-check", "mutants-filter-check", "mutants-selftest"):
        if not re.search(rf"^\s*just\b[^\n]*\b{recipe}\b", runs("mutants-pr"), re.M):
            err("mutants-pr-shape", f"{rel}: mutants-pr must run `just {recipe}` (M2.X2)")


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
        # linux runs the unit tier out of the archive it just built; windows builds it natively.
        unit = "ci/run-archived.sh test-bins test-unit" if name == "linux" else "just test-unit"
        for cmd in (unit, "just e2e-build", "ci/nextest-archive.sh"):
            if not re.search(rf"^\s*{re.escape(cmd)}(\s|$)", runs, re.M):
                err(rule, f"{rel}: job `{name}` must run `{cmd}`")
        if bundle not in job_artifacts(job, "upload"):
            err(rule, f"{rel}: job `{name}` must upload the `{bundle}` artifact")
        cache = [s for s in steps_of(job) if isinstance(s, dict) and str(s.get("uses", "")).startswith("Swatinem/rust-cache@")]
        cache_id = cache[0].get("id") if cache else None
        if not cache_id or f"steps.{cache_id}.outputs.cache-hit" not in str((job.get("outputs") or {}).get("warm", "")):
            err(rule, f"{rel}: job `{name}` must export `outputs.warm` from its rust-cache step's `cache-hit`")

    linux_container = container_of(jobs.get("linux", {}))
    shapes = (
        ("int-linux", "linux", "test-bins-linux", "test-int", 600, True),
        ("e2e-linux", "linux", "test-bins-linux", "e2e --tier fast", 600, True),
        ("int-windows", "windows", "test-bins-windows", "test-int", 900, False),
        ("e2e-windows", "windows", "test-bins-windows", "e2e --tier fast", 900, False),
    )
    for name, build, bundle, recipe, limit, sharded in shapes:
        job = jobs.get(name)
        if job is None:
            continue
        if build not in needs(job):
            err(rule, f"{rel}: job `{name}` must `needs: {build}` (it runs that job's bundle)")
        if bundle not in job_artifacts(job, "download"):
            err(rule, f"{rel}: job `{name}` must download the `{bundle}` artifact")
        runs = job_runs(job)
        part = r'\s+--partition\s+"?hash:\$\{\{ matrix\.shard \}\}/2"?' if sharded else ""
        # The Linux jobs are root containers: the suites run as `zk` (permission tests mean nothing as root).
        as_user = r"ci/as-user\.sh zk " if sharded else ""
        if not re.search(rf"^\s*{as_user}ci/run-archived\.sh test-bins {re.escape(recipe)}{part}\s*$", runs, re.M):
            want = ("ci/as-user.sh zk " if sharded else "") + f"ci/run-archived.sh test-bins {recipe}" + (' --partition "hash:${{ matrix.shard }}/2"' if sharded else "")
            err(rule, f"{rel}: job `{name}` must run `{want}`")
        if not re.search(rf"ci/budget\.sh {build} {limit} \"\$\{{\{{ needs\.{build}\.outputs\.warm \}}\}}\"", runs):
            err(rule, f"{rel}: job `{name}` must run `ci/budget.sh {build} {limit} \"${{{{ needs.{build}.outputs.warm }}}}\"` (runtime budget)")
        matrix = (job.get("strategy") or {}).get("matrix") or {}
        if sharded and matrix.get("shard") != [1, 2]:
            err(rule, f"{rel}: job `{name}` needs `strategy.matrix.shard: [1, 2]`, found {matrix.get('shard')!r}")
        if not sharded and "shard" in matrix:
            err(rule, f"{rel}: job `{name}` must not be sharded")
        if sharded and container_of(job) != linux_container:
            err(rule, f"{rel}: job `{name}` must use linux's container, found {container_of(job)!r}")
        if sharded and not re.search(r"^\s*ci/provision-linux\.sh --runtime\s*$", runs, re.M):
            err("ci-image", f"{rel}: job `{name}` must run `ci/provision-linux.sh --runtime` (the packages of ci/images/linux/Dockerfile)")

    smoke = jobs.get("smoke-2204")
    if smoke is not None:
        runs = job_runs(smoke)
        cli = runs.find("./bin/zookeepr --version")
        install = runs.find("ci/runtime-packages.txt")
        if not (0 <= cli < install):
            err("smoke-packages", f"{rel}: job `smoke-2204` must run `./bin/zookeepr --version` before it installs ci/runtime-packages.txt (the static CLI needs no package)")
        if not (ROOT / "ci/runtime-packages.txt").exists():
            err("smoke-packages", "ci/runtime-packages.txt does not exist")

    for name in ("linux", "lint-linux", "doctest-linux", "release-linux", "musl-linux"):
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

    # ci-image: the Dockerfile builds on the digest the Linux jobs run in.
    dockerfile = ROOT / "ci/images/linux/Dockerfile"
    if not dockerfile.exists():
        err("ci-image", "ci/images/linux/Dockerfile does not exist")
    else:
        m = re.search(r"^FROM\s+(\S+)", dockerfile.read_text(), re.M)
        if not m or m.group(1) != linux_container:
            err("ci-image", f"ci/images/linux/Dockerfile: FROM {m.group(1) if m else None!r} != linux container {linux_container!r}")
        if "provision-linux.sh" not in dockerfile.read_text():
            err("ci-image", "ci/images/linux/Dockerfile must install its packages with ci/provision-linux.sh")
    for path in ("ci/provision-linux.sh", "ci/apt-packages.txt", "ci/images/linux/packages.txt"):
        if not (ROOT / path).exists():
            err("ci-image", f"{path} does not exist")


def check_mutants_nightly(rel: str, doc, pins: dict) -> None:
    """mutants-nightly-shape (AC-BUILD-25, M2.X2)."""
    rule = "mutants-nightly-shape"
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
    want = f" --shard ${{{{ matrix.k }}}}/{n} --sharding round-robin --no-shuffle"
    if len(shard_cmds) != 1 or (n is not None and shard_cmds[0].rstrip() != want):
        err(rule, f"{rel}: shard must run exactly `ci/mutants-gate.sh shard{want}` (denominator = matrix size, same arguments in every shard); found {shard_cmds!r}")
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
    if not exe:
        if os.environ.get("CI_LINT_REQUIRE_ACTIONLINT") == "1":
            err("yaml-parses", "actionlint is required here (CI_LINT_REQUIRE_ACTIONLINT=1) but not installed")
        else:
            print("ci-lint: actionlint not installed, skipping its checks", file=sys.stderr)
        return
    r = subprocess.run([exe, "-no-color", *map(str, files)], capture_output=True, text=True, cwd=ROOT)
    if r.returncode != 0:
        for line in (r.stdout + r.stderr).strip().splitlines():
            err("yaml-parses", f"actionlint: {line}")


def main() -> int:
    pins = justfile_pins()
    recipes = justfile_recipes()
    workflows = sorted((ROOT / ".github/workflows").glob("*.yml"))
    actions = sorted((ROOT / ".github/actions").glob("*/action.yml"))
    if not (ROOT / ".github/workflows/ci.yml").exists():
        err("ci-jobs", ".github/workflows/ci.yml does not exist")
    if not (ROOT / ".github/workflows/mutants-nightly.yml").exists():
        err("mutants-nightly-shape", ".github/workflows/mutants-nightly.yml does not exist")
    for path in workflows:
        rel = str(path.relative_to(ROOT))
        text = path.read_text()
        doc = load_yaml(path)
        if doc is None:
            continue
        check_workflow_generic(rel, text, doc, recipes)
        if path.name == "ci.yml":
            check_ci_yml(rel, text, doc, pins)
        if path.name == "mutants-nightly.yml":
            check_mutants_nightly(rel, doc, pins)
    for path in actions:
        doc = load_yaml(path)
        if doc is not None:
            check_uses(str(path.relative_to(ROOT)), doc)
            check_continue_on_error(str(path.relative_to(ROOT)), doc)
    check_nextest()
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
