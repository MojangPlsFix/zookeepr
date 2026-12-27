"""ci-lint rules for the release workflow and the UI smoke (ROADMAP M5.B1, M5.B4; PLAN §Release artifacts; D55), called
by ci/ci-lint.py with itself as `lint` (its err/load_yaml/steps_of/runs_on/needs_list/container_of/job_runs helpers).

  release-shape   release.yml exists; triggers are exactly `push: tags: ["v*"]` and `workflow_dispatch`; the toolchain pins
                  follow ci.yml's rules (cache-key, zig-pin); jobs `version`, `linux`, `smoke-linux`, `windows`,
                  `publish`. `linux` runs in ci.yml's `linux` image and runs `just dist`, `just no-test-hooks` and the
                  steps `tarball-manifest` (ci/dist-manifest.py); `windows` on windows-2025 runs `just dist` and the steps
                  `zip-manifest`, `linux-binary-identical`, `conpty-hashes`, `vcruntime-import-check`
                  (ci/dist-imports.ps1), `version-smoke`, `ui-smoke`, `no-test-hooks`, `one-line-install` (install.ps1
                  piped into Invoke-Expression, AC-PKG-28); `publish` needs every other job, runs only on tags, is the
                  only job with `contents: write`, verifies SHA256SUMS (`sha256sums-verify`) and creates the release
                  with `gh release create --latest`, never `--prerelease` (the one-line installs' /releases/latest/
                  URL never resolves to a prerelease, DECISIONS 2026-12-20). No secret
                  but GITHUB_TOKEN (AC-PKG-06), no build with `--features` (AC-BUILD-19)
  smoke-packages  every clean-22.04 smoke job (ci.yml `smoke-2204`, release.yml `smoke-linux`) runs `ci/smoke-2204.sh cli`
                  (the static CLI needs no package) before it installs ci/runtime-packages.txt, then `ci/smoke-2204.sh app`
  e2e-gate        (M5.B6) release.yml's `e2e-gate` runs ci/release-gate.py (selftest, then `e2e` with the tag's commit and the
                  version job's `prerelease`), has `actions: write` (it dispatches e2e-nightly.yml) and no `if`, uploads
                  the `e2e-gate` artifact that `publish` downloads and appends to the release body, outside the assets
                  (AC-PKG-06: five assets). ci/release-gate.py requires `e2e-linux-full`, `e2e-windows-full` and `e2e-wsl`,
                  waives none of them, and reads the local WSL2 record from `WSL2_NOTES = "refs/notes/e2e-wsl2"`;
                  e2e-nightly.yml defines the first two
  release-mutation-gate  (M5.X6) `mutation-gate` runs ci/check-mutants-skips.sh, ci/release-gate.py `mutants` and
                  ci/mutants-report.sh (the one place the 90 % threshold lives) on the shards, with `actions: write` and no
                  `if`; release.yml never states the threshold itself
  ui-smoke        (M5.B4) those jobs then install ci/smoke-display-packages.txt and run ci/smoke-display.sh (Xvfb and
                  headless weston); ci.yml `release-windows` and release.yml `windows` run `zookeepr-app.exe --smoke`
"""
import re
from pathlib import Path

RELEASE = "release-shape"
E2E_GATE = "e2e-gate"
MUTATION_GATE = "release-mutation-gate"
SMOKE_PKGS = "smoke-packages"
UI_SMOKE = "ui-smoke"
# The nightly job groups a tag needs green (DECISIONS 2026-12-17, 2026-12-22).
REQUIRED_E2E = ["e2e-linux-full", "e2e-windows-full", "e2e-wsl", "int-linux-full", "int-windows-full", "systemd-linux",
                "offline-guard", "git-matrix", "shell-matrix"]


def steps_named(lint, job: dict) -> dict:
    return {s.get("name"): s for s in lint.steps_of(job) if isinstance(s, dict) and s.get("name")}


def check_smoke_2204(lint, rel: str, name: str, job: dict) -> None:
    runs = lint.job_runs(job)
    at = {key: runs.find(text) for key, text in (
        ("cli", "ci/smoke-2204.sh cli "),
        ("runtime", "ci/smoke-2204.sh packages ci/runtime-packages.txt"),
        ("app", "ci/smoke-2204.sh app "),
        ("display", "ci/smoke-2204.sh packages ci/smoke-display-packages.txt"),
        ("smoke", "ci/smoke-display.sh "),
    )}
    if not (0 <= at["cli"] < at["runtime"] < at["app"]):
        lint.err(SMOKE_PKGS, f"{rel}: job `{name}` must run `ci/smoke-2204.sh cli`, then install ci/runtime-packages.txt, then `ci/smoke-2204.sh app` (the static CLI needs no package)")
    if not (at["runtime"] < at["display"] < at["smoke"]):
        lint.err(UI_SMOKE, f"{rel}: job `{name}` must install ci/smoke-display-packages.txt after the runtime packages, then run ci/smoke-display.sh")
    for path in ("ci/runtime-packages.txt", "ci/smoke-display-packages.txt"):
        if not (lint.ROOT / path).exists():
            lint.err(SMOKE_PKGS, f"{path} does not exist")


def check_windows_smoke(lint, rel: str, name: str, job: dict) -> None:
    if not re.search(r"zookeepr-app\.exe --smoke\b", lint.job_runs(job)):
        lint.err(UI_SMOKE, f"{rel}: job `{name}` must run `zookeepr-app.exe --smoke`")


def check_ci_yml(lint, rel: str, jobs: dict) -> None:
    if "smoke-2204" in jobs:
        check_smoke_2204(lint, rel, "smoke-2204", jobs["smoke-2204"])
    if "release-windows" in jobs:
        check_windows_smoke(lint, rel, "release-windows", jobs["release-windows"])


def gate_job(lint, rule: str, rel: str, jobs: dict, name: str):
    """The gate job `name` when it exists and cannot be skipped or run without `actions: write`."""
    job = jobs.get(name)
    if job is None:
        lint.err(rule, f"{rel}: job `{name}` is missing")
        return None
    if "if" in job:
        lint.err(rule, f"{rel}: job `{name}` must always run (no `if`): `publish` needs it")
    if (job.get("permissions") or {}).get("actions") != "write":
        lint.err(rule, f"{rel}: job `{name}` needs `permissions: actions: write` (it dispatches the nightly workflow)")
    return job


def uploads_artifact(lint, job: dict, name: str) -> bool:
    return name in lint.job_artifacts(job, "upload")


def check_gates(lint, rel: str, jobs: dict) -> None:
    gate = Path(lint.ROOT / "ci/release-gate.py")
    gate_text = gate.read_text() if gate.exists() else ""
    if not gate_text:
        lint.err(E2E_GATE, "ci/release-gate.py does not exist")

    e2e = gate_job(lint, E2E_GATE, rel, jobs, "e2e-gate")
    if e2e is not None:
        runs = lint.job_runs(e2e)
        if "ci/release-gate.py --selftest" not in runs:
            lint.err(E2E_GATE, f"{rel}: job `e2e-gate` must run `ci/release-gate.py --selftest`")
        m = re.search(r"ci/release-gate\.py e2e\b[^\n]*(?:\\\n[^\n]*)*", runs)
        if not m or '--sha "$GITHUB_SHA"' not in m.group(0) or '--prerelease "$PRERELEASE"' not in m.group(0):
            lint.err(E2E_GATE, f"{rel}: job `e2e-gate` must run `ci/release-gate.py e2e --sha \"$GITHUB_SHA\" … --prerelease \"$PRERELEASE\"`")
        if (e2e.get("env") or {}).get("PRERELEASE") != "${{ needs.version.outputs.prerelease }}":
            lint.err(E2E_GATE, f"{rel}: job `e2e-gate` must take PRERELEASE from the version job's `prerelease` output")
        if "version" not in lint.needs_list(e2e):
            lint.err(E2E_GATE, f"{rel}: job `e2e-gate` must need `version`")
        if not uploads_artifact(lint, e2e, "e2e-gate"):
            lint.err(E2E_GATE, f"{rel}: job `e2e-gate` must upload the `e2e-gate` artifact (report and release notes)")
        pub = jobs.get("publish", {})
        if "e2e-gate" not in [(s.get("with") or {}).get("name") for s in lint.steps_of(pub) if isinstance(s, dict)]:
            lint.err(E2E_GATE, f"{rel}: job `publish` must download the `e2e-gate` artifact")
        if "gate/notes-e2e.md" not in lint.job_runs(pub):
            lint.err(E2E_GATE, f"{rel}: job `publish` must append gate/notes-e2e.md (the tests' line and its warning) to the release body")
        downloads = [s.get("with") or {} for s in lint.steps_of(pub) if isinstance(s, dict)]
        if any(w.get("name") == "e2e-gate" and w.get("path") == "release-assets" for w in downloads):
            lint.err(E2E_GATE, f"{rel}: the e2e-gate artifact must not land in release-assets/ (the release has exactly five assets)")
    # The required groups live in ci/release-gate.py; the nightly must define the ones that can run today.
    m = re.search(r"^REQUIRED_E2E = \((.*?)\)", gate_text, re.M | re.S)
    required = re.findall(r'"([^"]+)"', m.group(1)) if m else []
    if required != REQUIRED_E2E:
        lint.err(E2E_GATE, f"ci/release-gate.py: REQUIRED_E2E must be {', '.join(REQUIRED_E2E)}, found {required}")
    if "WAIVABLE" in gate_text:
        lint.err(E2E_GATE, "ci/release-gate.py: no e2e group may be waived (e2e-wsl runs on GitHub's runner under WSL1)")
    if not re.search(r'^WSL2_NOTES = "refs/notes/e2e-wsl2"$', gate_text, re.M):
        lint.err(E2E_GATE, "ci/release-gate.py: the local WSL2 record must be read from WSL2_NOTES = \"refs/notes/e2e-wsl2\"")
    nightly = lint.ROOT / ".github/workflows/e2e-nightly.yml"
    nightly_doc = lint.load_yaml(nightly) if nightly.exists() else None
    for name in required:
        if name not in ((nightly_doc or {}).get("jobs") or {}):
            lint.err(E2E_GATE, f"e2e-nightly.yml does not define `{name}`, which the e2e-gate requires")

    mut = gate_job(lint, MUTATION_GATE, rel, jobs, "mutation-gate")
    if mut is not None:
        runs = lint.job_runs(mut)
        for needle in ("ci/check-mutants-skips.sh", "ci/release-gate.py mutants", "ci/mutants-report.sh", "ci/release-gate.py --selftest"):
            if needle not in runs:
                lint.err(MUTATION_GATE, f"{rel}: job `mutation-gate` must run `{needle}`")
        if re.search(r"\b90\b|MIN_PERCENT", runs):
            lint.err(MUTATION_GATE, f"{rel}: job `mutation-gate` must not state the threshold: ci/mutants-report.sh owns it")
        nightly_shards = re.search(r"--shard \$\{\{ matrix\.k \}\}/(\d+)",
                                   (lint.ROOT / ".github/workflows/mutants-weekly.yml").read_text())
        want = f"ci/mutants-report.sh --full-tree {nightly_shards.group(1) if nightly_shards else 'N'} "
        if want not in runs:
            lint.err(MUTATION_GATE, f"{rel}: job `mutation-gate` must judge the whole tree: `{want}…` (the nightly's shard count)")
        if not (re.search(r"ci/release-gate\.py mutants\b", runs) and runs.find("ci/release-gate.py mutants") < runs.find("ci/mutants-report.sh")):
            lint.err(MUTATION_GATE, f"{rel}: job `mutation-gate` must fetch the shards before it judges them")


def check_release(lint, rel: str, text: str, doc, pins: dict, linux_image) -> None:
    err = lambda msg: lint.err(RELEASE, f"{rel}: {msg}")  # noqa: E731
    on = doc.get("on", doc.get(True)) or {}
    push = on.get("push") if isinstance(on, dict) else None
    if not isinstance(on, dict) or set(on) != {"push", "workflow_dispatch"} or not isinstance(push, dict) \
            or set(push) != {"tags"} or push.get("tags") != ["v*"]:
        err("triggers must be exactly `push: tags: [\"v*\"]` and `workflow_dispatch`")
    lint.check_toolchain_pins(rel, doc, pins)
    jobs = doc.get("jobs") or {}
    for name in ("version", "linux", "smoke-linux", "windows", "publish"):
        if name not in jobs:
            err(f"job `{name}` is missing")
    check_gates(lint, rel, jobs)  # `e2e-gate` (M5.B6) and `mutation-gate` (M5.X6); publish needs them like the rest.
    unexpected = set(jobs) - {"version", "linux", "smoke-linux", "windows", "publish", "e2e-gate", "mutation-gate"}
    if unexpected:
        err(f"unexpected jobs {sorted(unexpected)}")

    linux = jobs.get("linux", {})
    if linux_image and lint.container_of(linux) != linux_image:
        err(f"job `linux` must build in ci.yml's linux image {linux_image!r}, found {lint.container_of(linux)!r}")
    runs = lint.job_runs(linux)
    for cmd in ("just fetch", "just dist", "just no-test-hooks"):
        if not re.search(rf"^\s*{re.escape(cmd)}(\s|$)", runs, re.M):
            err(f"job `linux` must run `{cmd}`")
    if not re.search(r"ci/size-check\.py\b.*musl/release/zookeepr\b.*release/zookeepr-app\b", str(steps_named(lint, linux).get("binary-size", {}).get("run", ""))):
        err("job `linux` needs a `binary-size` step running ci/size-check.py on both programs (AC-BUD-16)")
    if "ci/dist-manifest.py" not in str(steps_named(lint, linux).get("tarball-manifest", {}).get("run", "")):
        err("job `linux` needs a `tarball-manifest` step running ci/dist-manifest.py (AC-PKG-04)")

    if "smoke-linux" in jobs:
        check_smoke_2204(lint, rel, "smoke-linux", jobs["smoke-linux"])

    win = jobs.get("windows", {})
    if win and lint.runs_on(win) != "windows-2025":
        err(f"job `windows` must run on windows-2025, found {lint.runs_on(win)}")
    if "linux" not in lint.needs_list(win):
        err("job `windows` must need `linux` (the zip's linux\\zookeepr is its artifact, AC-PKG-02)")
    if not re.search(r"^\s*just dist(\s|$)", lint.job_runs(win), re.M):
        err("job `windows` must run `just dist`")
    named = steps_named(lint, win)
    for step, needle in (("zip-manifest", "ci/dist-manifest.py"), ("linux-binary-identical", "sha256sum"),
                         ("conpty-hashes", "CONPTY_DLL_SHA256"), ("vcruntime-import-check", "ci/dist-imports.ps1"),
                         ("version-smoke", "--version"), ("ui-smoke", "--smoke"), ("no-test-hooks", "just no-test-hooks"),
                         ("binary-size", "ci/size-check.py"),
                         ("one-line-install", "Get-Content -Raw dist/install.ps1 | Invoke-Expression")):
        if needle not in str(named.get(step, {}).get("run", "")):
            err(f"job `windows` needs a `{step}` step running `{needle}`")
    if win:
        check_windows_smoke(lint, rel, "windows", win)

    pub = jobs.get("publish", {})
    missing = sorted(set(jobs) - {"publish"} - set(lint.needs_list(pub)))
    if missing:
        err(f"job `publish` must need every other job (no release unless all pass), missing {missing}")
    if str(pub.get("if", "")).replace(" ", "") != "github.ref_type=='tag'":
        err("job `publish` must run only on tags (`if: github.ref_type == 'tag'`)")
    for name, job in jobs.items():
        writes = (job.get("permissions") or {}).get("contents") == "write"
        if writes != (name == "publish"):
            err(f"job `{name}`: only `publish` has `contents: write`")
    if (doc.get("permissions") or {}).get("contents") != "read":
        err("top-level `permissions: contents: read` is required")
    # `publish` checks the repository out first: a tracked directory of the same name adds its files to the assets
    # (v0.1.0-alpha.1 failed on assets/). A dry run skips `publish`, so only this check sees it before a tag.
    for step in lint.steps_of(pub):
        if isinstance(step, dict) and str(step.get("uses", "")).startswith("actions/download-artifact@"):
            path = (step.get("with") or {}).get("path")
            if not path or (lint.ROOT / path).exists():
                err(f"job `publish` downloads an artifact into `{path}`: use a path that does not exist in the repository")
    named = steps_named(lint, pub)
    if "sha256sum -c SHA256SUMS" not in str(named.get("sha256sums-verify", {}).get("run", "")):
        err("job `publish` needs a `sha256sums-verify` step running `sha256sum -c SHA256SUMS` (AC-PKG-05)")
    pub_runs = lint.job_runs(pub)
    if "gh release create" not in pub_runs or "--latest" not in pub_runs or "ci/release-notes.sh" not in pub_runs \
            or re.search(r"--prerelease\b", pub_runs):
        err("job `publish` must create the release with `gh release create --latest`, the body from ci/release-notes.sh, never `--prerelease`")

    for m in re.finditer(r"secrets\.([A-Za-z0-9_]+)", text):
        if m.group(1) != "GITHUB_TOKEN":
            err(f"uses secret `{m.group(1)}`: the release uses no secret but GITHUB_TOKEN (unsigned, AC-PKG-06)")
    if re.search(r"--features\b|--all-features\b", "\n".join(lint.job_runs(j) for j in jobs.values())):
        err("builds with `--features`: release binaries never enable test-hooks or ui-test (AC-BUILD-19)")


def check(lint, pins: dict, ci_doc) -> None:
    ci_jobs = (ci_doc or {}).get("jobs") or {}
    check_ci_yml(lint, ".github/workflows/ci.yml", ci_jobs)
    path = lint.ROOT / ".github/workflows/release.yml"
    if not path.exists():
        lint.err(RELEASE, ".github/workflows/release.yml does not exist")
        return
    doc = lint.load_yaml(path)
    if doc is not None:
        linux_image = lint.container_of(ci_jobs.get("linux", {}))
        check_release(lint, ".github/workflows/release.yml", path.read_text(), doc, pins, linux_image)
