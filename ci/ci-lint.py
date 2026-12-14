#!/usr/bin/env python3
"""Workflow-shape lints (`just ci-lint`; ROADMAP M0.B6, AC-BUILD-10, AC-BUILD-22 job shape).

Checks .github/workflows/*.yml and .github/actions/*/action.yml. Later tasks extend RULES (M1.B1: the E2E jobs,
M2.X2: mutants-nightly-shape, M5.X6: release-mutation-gate). Every violation prints `ci-lint: <rule>: <message>`.
Needs python3 and `yq` (mikefarah, preinstalled on GitHub runners) to read YAML; runs `actionlint` when installed
(CI_LINT_REQUIRE_ACTIONLINT=1 makes a missing actionlint an error).

Rules:
  yaml-parses            every workflow and action file parses (and passes actionlint when available)
  pinned-actions         every `uses:` is owner/repo[/path]@<40 hex> (local ./ paths and digest-pinned docker:// excepted)
  no-continue-on-error   `continue-on-error` appears only on the ci.yml `windows` job, with a comment naming M0.B5b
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
                         `ci/mutants-gate.sh pr <(git diff origin/main...)`
  boundary-and-lint      linux runs `just boundary-check`; deny runs `just ci-lint`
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


def check_continue_on_error(rel: str, text: str, doc) -> None:
    jobs = doc.get("jobs") or {}
    for p, k, v in walk(doc):
        if k != "continue-on-error":
            continue
        job = p[1] if len(p) >= 2 and p[0] == "jobs" else None
        at_job_level = len(p) == 2
        if not (rel.endswith("workflows/ci.yml") and job == "windows" and at_job_level and v is True):
            err("no-continue-on-error", f"{rel}: `continue-on-error` outside the documented ci.yml `windows` job ({'/'.join(map(str, p)) or 'top level'})")
    if rel.endswith("workflows/ci.yml") and jobs.get("windows", {}).get("continue-on-error") is True:
        lines = text.splitlines()
        idx = next((i for i, l in enumerate(lines) if "continue-on-error" in l and not l.lstrip().startswith("#")), None)
        window = "\n".join(lines[max(0, (idx or 0) - 6): idx]) if idx is not None else ""
        if "M0.B5b" not in window:
            err("no-continue-on-error", f"{rel}: the windows job's `continue-on-error` needs a comment above it naming M0.B5b")


def check_workflow_generic(rel: str, text: str, doc, recipes: set) -> None:
    check_uses(rel, doc)
    check_continue_on_error(rel, text, doc)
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


def check_ci_yml(rel: str, text: str, doc, pins: dict) -> None:
    jobs = doc.get("jobs") or {}
    expect = {
        "deny": "ubuntu-24.04",
        "linux": "ubuntu-24.04",
        "smoke-2204": "ubuntu-24.04",
        "windows": "windows-2022",
        "mutants-pr": "ubuntu-24.04",
    }
    for name, runner in expect.items():
        if name not in jobs:
            err("ci-jobs", f"{rel}: job `{name}` is missing")
        elif runs_on(jobs[name]) != runner:
            err("ci-jobs", f"{rel}: job `{name}` must run on {runner}, not {runs_on(jobs[name])}")
    for name in ("linux", "smoke-2204"):
        c = jobs.get(name, {}).get("container")
        image = c.get("image") if isinstance(c, dict) else c
        if not isinstance(image, str) or not CONTAINER.match(image):
            err("ci-jobs", f"{rel}: job `{name}` needs `container: ubuntu:22.04@sha256:<64 hex>`, found {image!r}")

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
    for name in ("linux", "smoke-2204", "mutants-pr"):
        job = jobs.get(name, {})
        if name != "smoke-2204" and not any(isinstance(s, dict) and s.get("uses") == "./.github/actions/setup-zig" for s in steps_of(job)):
            err("zig-pin", f"{rel}: job `{name}` must set up Zig")

    def runs(job_name: str) -> str:
        return "\n".join(str(s.get("run", "")) for s in steps_of(jobs.get(job_name, {})) if isinstance(s, dict))

    if not re.search(r"^\s*just boundary-check\s*$", runs("linux"), re.M):
        err("boundary-and-lint", f"{rel}: job `linux` must run `just boundary-check`")
    if not re.search(r"^\s*just ci-lint\s*$", runs("deny"), re.M):
        err("boundary-and-lint", f"{rel}: job `deny` must run `just ci-lint`")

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
    for path in workflows:
        rel = str(path.relative_to(ROOT))
        text = path.read_text()
        doc = load_yaml(path)
        if doc is None:
            continue
        check_workflow_generic(rel, text, doc, recipes)
        if path.name == "ci.yml":
            check_ci_yml(rel, text, doc, pins)
    for path in actions:
        doc = load_yaml(path)
        if doc is not None:
            check_uses(str(path.relative_to(ROOT)), doc)
            check_continue_on_error(str(path.relative_to(ROOT)), path.read_text(), doc)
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
