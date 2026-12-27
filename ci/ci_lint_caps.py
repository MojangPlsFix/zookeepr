"""ci-lint rule `test-caps` (testing/E2E.md §2.7), run by ci/ci-lint.py.

A test that lacks a capability ends with `skip_without("<cap>", why)`, and passes only where `ZOOKEEPR_TEST_CAPS` does
not list `<cap>`. So a capability no job declares is a test that runs nowhere. This rule checks that
  - every step of a workflow that runs tests has a `ZOOKEEPR_TEST_CAPS` (its own, its job's or the workflow's; empty
    means "none"), listing known capabilities only;
  - every capability a test names is declared by a job on an OS that test's file is compiled for, unless CAPS marks it
    as one no hosted runner can provide.
It does not check that the declaring job's test selection includes the test.
"""
import re

RULE = "test-caps"
VAR = "ZOOKEEPR_TEST_CAPS"
# Every capability a test may skip for; a value says why no CI job provides it (the run is manual).
CAPS = {
    "root": None, "unprivileged": None, "userns": None, "systemd-user": None, "dbus": None, "sshd": None, "ssh-server": None, "ssh-windows": None, "previous-release": None, "static-core": None, "zsh": None, "fish": None, "pwsh": None,
    "xvfb": None, "weston": None, "taskbar": None, "pixels": None, "wsl": None,
    "node": None,
    "drvfs": "a repository on /mnt/c needs WSL2 (the manual git matrix)",
    "unelevated": "a hosted Windows runner is an administrator; the native gate before a release covers it",
    "pwsh-store": "PowerShell from the Microsoft Store is not on a hosted runner",
}
# Recipes and scripts that run test binaries.
RECIPES = r"(?:test|test-unit|test-int|test-root|e2e|e2e-wsl|ui-test|ui-soft-vk|ui-soft-gl|dogfood-check|git-fixtures-check|mutants-selftest|mutants-canary|mutants-filter-check|mutants-diff)"
RUNS_TESTS = re.compile(
    rf"\bjust\b[^\n]*?\s{RECIPES}(?![\w-])|\bcargo\s+(?:test|nextest\s+run|mutants)\b"
    r"|\bci/(?:run-archived|nightly-run|offline-run|mutants-gate)\.sh\b")
CALL = re.compile(r"(?<!fn )\bskip_without\(\s*(\"([^\"\n]*)\")?")
COMMENT = re.compile(r"//[^\n]*")


def variants(job: dict, value: str) -> list[str]:
    """`value`, or what each `strategy.matrix.include` entry gives its `${{ matrix.<key> }}`."""
    m = re.fullmatch(r"\$\{\{\s*matrix\.([\w-]+)\s*\}\}", value)
    if not m:
        return [value]
    include = ((job.get("strategy") or {}).get("matrix") or {}).get("include") or []
    return [str(entry.get(m.group(1), "")) for entry in include] or [value]


def declarations(lint, rel: str, doc: dict) -> list[tuple[str, set]]:
    """(os, capabilities) of every test-running step of one workflow."""
    found = []
    for name, job in (doc.get("jobs") or {}).items():
        for step in lint.steps_of(job):
            if not (isinstance(step, dict) and RUNS_TESTS.search(str(step.get("run", "")))):
                continue
            declared = None
            for env in (step.get("env"), job.get("env"), doc.get("env")):
                if isinstance(env, dict) and VAR in env:
                    declared = str(env[VAR] or "")
                    break
            if declared is None:
                lint.err(RULE, f"{rel}: job `{name}` runs tests without {VAR} (list what it has, or set it empty)")
                break
            # Matrix legs pair their OS with their capabilities by position.
            oses, lists = variants(job, lint.runs_on(job)), variants(job, declared)
            for i in range(max(len(oses), len(lists))):
                os_name = "windows" if "windows" in oses[i % len(oses)] else "linux"
                caps = {c.strip() for c in lists[i % len(lists)].split(",") if c.strip()}
                for cap in sorted(caps - set(CAPS)):
                    lint.err(RULE, f"{rel}: job `{name}` declares the unknown capability `{cap}` (ci/ci_lint_caps.py)")
                found.append((os_name, caps))
    return found


def platform(path, text: str) -> str | None:
    """The one OS `path` is compiled for, by its name or its `#![cfg(…)]`; None when it is both."""
    cfg = " ".join(re.findall(r"^#!\[cfg\((.*)\)\]", text, re.M)) + " " + path.stem
    windows = bool(re.search(r"(?<![a-z])windows(?![a-z])", cfg))
    linux = bool(re.search(r"(?<![a-z])(?:linux|unix)(?![a-z])", cfg))
    return None if windows == linux else "windows" if windows else "linux"


def check(lint) -> None:
    root = lint.ROOT
    declared = []
    for path in sorted((root / ".github/workflows").glob("*.yml")):
        doc = lint.load_yaml(path)
        if doc is not None:
            declared += declarations(lint, path.relative_to(root).as_posix(), doc)
    used = {}
    for path in sorted(set(root.glob("crates/*/src/**/*.rs")) | set(root.glob("crates/*/tests/**/*.rs"))):
        text = path.read_text(encoding="utf-8")
        if "skip_without(" not in text:
            continue
        code = COMMENT.sub("", text)
        for m in CALL.finditer(code):
            where = path.relative_to(root).as_posix()
            if m.group(1) is None:
                lint.err(RULE, f"{where}: name the capability of `skip_without` as a string literal")
            elif m.group(2) not in CAPS:
                lint.err(RULE, f"{where}: `{m.group(2)}` is no known capability: add it to CAPS in ci/ci_lint_caps.py")
            else:
                used.setdefault((m.group(2), platform(path, text)), where)
    for (cap, os_name), where in sorted(used.items(), key=lambda u: (u[0][0], u[1])):
        if CAPS[cap] is None and not any(cap in caps and os_name in (None, job_os) for job_os, caps in declared):
            on = f" on {os_name}" if os_name else ""
            lint.err(RULE, f"{where}: no CI job{on} declares `{cap}` in {VAR}, so this test runs nowhere")
