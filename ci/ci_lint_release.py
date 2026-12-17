"""ci-lint rules for the release workflow and the UI smoke (ROADMAP M5.B1, M5.B4; PLAN §Release artifacts; D55), called
by ci/ci-lint.py with itself as `lint` (its err/load_yaml/steps_of/runs_on/needs_list/container_of/job_runs helpers).

  release-shape   release.yml exists; triggers are exactly `push: tags: ["v*"]` and `workflow_dispatch`; the toolchain pins
                  follow ci.yml's rules (cache-key, zig-pin); jobs `version`, `linux`, `smoke-linux`, `windows`,
                  `publish`. `linux` runs in ci.yml's `linux` image and runs `just dist`, `just no-test-hooks` and the
                  steps `tarball-manifest` (ci/dist-manifest.py); `windows` on windows-2025 runs `just dist` and the steps
                  `zip-manifest`, `linux-binary-identical`, `conpty-hashes`, `vcruntime-import-check`
                  (ci/dist-imports.ps1), `version-smoke`, `ui-smoke`, `no-test-hooks`; `publish` needs every other job,
                  runs only on tags, is the only job with `contents: write`, verifies SHA256SUMS (`sha256sums-verify`)
                  and creates the release with `gh release create`, a prerelease for a pre-release version. No secret
                  but GITHUB_TOKEN (AC-PKG-06), no build with `--features` (AC-BUILD-19)
  smoke-packages  every clean-22.04 smoke job (ci.yml `smoke-2204`, release.yml `smoke-linux`) runs `ci/smoke-2204.sh cli`
                  (the static CLI needs no package) before it installs ci/runtime-packages.txt, then `ci/smoke-2204.sh app`
  ui-smoke        (M5.B4) those jobs then install ci/smoke-display-packages.txt and run ci/smoke-display.sh (Xvfb and
                  headless weston); ci.yml `release-windows` and release.yml `windows` run `zookeepr-app.exe --smoke`
"""
import re

RELEASE = "release-shape"
SMOKE_PKGS = "smoke-packages"
UI_SMOKE = "ui-smoke"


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
    # The gates of M5.B6 (`e2e-gate`) and M5.X6 (`mutation-gate`) join later; publish needs them like the rest.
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
                         ("version-smoke", "--version"), ("ui-smoke", "--smoke"), ("no-test-hooks", "just no-test-hooks")):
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
    named = steps_named(lint, pub)
    if "sha256sum -c SHA256SUMS" not in str(named.get("sha256sums-verify", {}).get("run", "")):
        err("job `publish` needs a `sha256sums-verify` step running `sha256sum -c SHA256SUMS` (AC-PKG-05)")
    pub_runs = lint.job_runs(pub)
    if "gh release create" not in pub_runs or "--prerelease" not in pub_runs or "ci/release-notes.sh" not in pub_runs:
        err("job `publish` must create the release with `gh release create`, the body from ci/release-notes.sh, `--prerelease` for a pre-release version")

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
