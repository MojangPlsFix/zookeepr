#!/usr/bin/env python3
"""Test policy checks of the `test-policy` job (ROADMAP M1.B1, testing/E2E.md §5.5, §5.6, AC-BUILD-10).

  python3 ci/test-policy.py             run the checks on this checkout
  python3 ci/test-policy.py --selftest  prove that each rule fails on a seeded violation

Rules (each violation prints `test-policy: <rule>: <message>`):
  no-retries       no `retries` other than 0 in a nextest config, no `--retries` flag or NEXTEST_RETRIES in a workflow,
                   the justfile or a ci/ script (a flaky test is fixed, never retried)
  fast-no-testkit  no `fast_*` test target (the mutation suite, which runs per mutant) names `zookeepr_testkit`, in its
                   root file or in the modules under the directory of the same stem
The testkit boundary rule (`just boundary-check`), `just no-test-hooks` and the `just e2e-coverage`/`just ui-coverage`
lints (ci/e2e-coverage.py, ci/ui-coverage.py) run next to this script in the job; the quarantine checks join in M2.B1.
"""
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RETRIES_TOML = re.compile(r"^\s*retries\s*=\s*(.+?)\s*(#.*)?$")
RETRIES_FLAG = re.compile(r"--retries\b|\bNEXTEST_RETRIES\b")
# The checker itself and ci-lint name the flag in order to forbid it.
FLAG_EXEMPT = {"ci/test-policy.py", "ci/ci-lint.py"}


def check_no_retries(root: Path) -> list[str]:
    problems = []
    for path in sorted(root.glob(".config/**/*.toml")):
        for i, line in enumerate(path.read_text().splitlines(), 1):
            m = RETRIES_TOML.match(line)
            if m and m.group(1) != "0":
                problems.append(f"no-retries: {path.relative_to(root)}:{i}: retries = {m.group(1)} (must be 0)")
    files = [root / "justfile"]
    for pattern in (".github/workflows/*.yml", ".github/actions/*/action.yml", "ci/*.sh", "ci/*.py", "ci/*.ps1"):
        files += sorted(root.glob(pattern))
    for path in files:
        rel = str(path.relative_to(root))
        if rel in FLAG_EXEMPT or not path.is_file():
            continue
        for i, line in enumerate(path.read_text().splitlines(), 1):
            if RETRIES_FLAG.search(line):
                problems.append(f"no-retries: {rel}:{i}: sets a test retry (a flaky test is fixed, never retried)")
    return problems


def fast_targets(metadata: dict) -> list[tuple[str, Path]]:
    """(name, root source file) of every integration-test target named `fast_*`."""
    found = []
    for pkg in metadata["packages"]:
        for target in pkg["targets"]:
            if "test" in target["kind"] and target["name"].startswith("fast_"):
                found.append((target["name"], Path(target["src_path"])))
    return found


def check_fast_no_testkit(metadata: dict) -> list[str]:
    problems = []
    for name, src in fast_targets(metadata):
        files = [src]
        module_dir = src.with_suffix("")
        if module_dir.is_dir():
            files += sorted(module_dir.rglob("*.rs"))
        for f in files:
            if f.is_file() and "zookeepr_testkit" in f.read_text():
                problems.append(f"fast-no-testkit: `{name}` ({f}) imports zookeepr_testkit; a fast_* target is a mutation-suite target and must not spawn processes")
    return problems


def cargo_metadata(root: Path) -> dict:
    r = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--no-deps"],
        capture_output=True, text=True, cwd=root,
    )
    if r.returncode != 0:
        print(f"test-policy: cargo metadata failed: {r.stderr.strip()}", file=sys.stderr)
        sys.exit(2)
    return json.loads(r.stdout)


def selftest() -> int:
    failures = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / ".config").mkdir()
        (root / ".github/workflows").mkdir(parents=True)
        (root / "ci").mkdir()
        (root / "justfile").write_text("test:\n    cargo nextest run\n")
        (root / ".config/nextest.toml").write_text("[profile.default]\nretries = 0  # none\n")
        (root / ".github/workflows/ci.yml").write_text("run: cargo nextest run\n")
        if check_no_retries(root):
            failures.append("a clean tree reported no-retries problems")
        (root / ".config/nextest.toml").write_text("[profile.default]\nretries = 2\n")
        if not any("nextest.toml:2" in p for p in check_no_retries(root)):
            failures.append("retries = 2 in nextest.toml was not reported")
        (root / ".config/nextest.toml").write_text("[profile.ci]\nretries = { backoff = \"fixed\", count = 1 }\n")
        if not check_no_retries(root):
            failures.append("a retries table in nextest.toml was not reported")
        (root / ".config/nextest.toml").write_text("")
        (root / "justfile").write_text("test:\n    cargo nextest run --retries 1\n")
        if not any("justfile:2" in p for p in check_no_retries(root)):
            failures.append("--retries in the justfile was not reported")
        (root / "justfile").write_text("")
        (root / "ci/run.sh").write_text("NEXTEST_RETRIES=3 cargo nextest run\n")
        if not any("ci/run.sh:1" in p for p in check_no_retries(root)):
            failures.append("NEXTEST_RETRIES in a ci script was not reported")

        tests = root / "crates/a/tests"
        (tests / "fast_ok").mkdir(parents=True)
        (tests / "fast_ok.rs").write_text("mod sub;\n")
        (tests / "fast_ok/sub.rs").write_text("fn f() {}\n")
        (tests / "fast_bad.rs").write_text("use zookeepr_testkit::Instance;\n")
        (tests / "fast_deep.rs").write_text("mod deep;\n")
        (tests / "fast_deep").mkdir()
        (tests / "fast_deep/deep.rs").write_text("use zookeepr_testkit as kit;\n")
        (tests / "int_kit.rs").write_text("use zookeepr_testkit::Instance;\n")

        def target(name, kind="test"):
            return {"name": name, "kind": [kind], "src_path": str(tests / f"{name}.rs")}

        meta = {"packages": [{"targets": [target("fast_ok"), target("fast_bad"), target("fast_deep"), target("int_kit"),
                                          target("fast_lib", "lib")]}]}
        got = check_fast_no_testkit(meta)
        flagged = sorted(re.search(r"`(\w+)`", p).group(1) for p in got)
        if flagged != ["fast_bad", "fast_deep"]:
            failures.append(f"fast-no-testkit flagged {flagged}, expected ['fast_bad', 'fast_deep']")
    for f in failures:
        print(f"test-policy: selftest: {f}", file=sys.stderr)
    if failures:
        return 1
    print("test-policy: selftest ok")
    return 0


def main() -> int:
    if "--selftest" in sys.argv[1:]:
        return selftest()
    problems = check_no_retries(ROOT) + check_fast_no_testkit(cargo_metadata(ROOT))
    for p in problems:
        print(f"test-policy: {p}", file=sys.stderr)
    if problems:
        print(f"test-policy: {len(problems)} problem(s)", file=sys.stderr)
        return 1
    print("test-policy: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
