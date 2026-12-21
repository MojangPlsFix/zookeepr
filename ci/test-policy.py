#!/usr/bin/env python3
"""Test policy checks of the `test-policy` job (ROADMAP M1.B1, testing/E2E.md §5.5, §5.6, AC-BUILD-10).

  python3 ci/test-policy.py             run the checks on this checkout
  python3 ci/test-policy.py --selftest  prove that each rule fails on a seeded violation

Rules (each violation prints `test-policy: <rule>: <message>`):
  no-retries       no `retries` other than 0 in a nextest config, no `--retries` flag or NEXTEST_RETRIES in a workflow,
                   the justfile or a ci/ script (a flaky test is fixed, never retried)
  fast-no-testkit  no `fast_*` test target (the mutation suite, which runs per mutant) names `zookeepr_testkit`, in its
                   root file or in the modules under the directory of the same stem
  unit-root-safe   no unit-tier source (crates/*/src, `fast_*` targets) makes IO fail through permission bits
                   (`from_mode(0o5xx)` and other modes without owner write, `set_readonly(true)`) unless the file checks
                   for root (`is_root`, `geteuid`, `getuid`): CI runs the unit tier as root, which ignores them
                   (docs/RULES.md `root-assumption`, wave20's files_tests.rs)
  no-long-sleep    no test source (crates/*/tests, `*_tests.rs`/`tests.rs` under src, the testkit, inline `#[cfg(test)]`
                   modules and `#[test]` functions) sleeps a literal over 100 ms (AGENTS.md: use an injected clock)
  test-areas       ci/test-areas.txt (the suites of `just test-int`) matches the targets: every integration target that
                   is not `fast_*`, an `e2e_*` journey or `ui` is in an area (a line not named `INT-nn`), every pattern
                   matches a target, and every area ci/affected.sh picks is declared
  harness-names    no production Rust source names a harness of the core's table (`Harness::Claude`, or its key or
                   OSC 7501 app id compared or matched as a string) outside the core's `agent/` and the app's icon
                   table (HARNESS_OWNERS): other code asks the harness's `Spec` for the fact it needs
  Exceptions sit on the line or the line above, with a reason: `// root-safe: <reason>`, `// sleep: <reason>`,
  `// harness-name: <reason>`.
The testkit boundary rule (`just boundary-check`), `just no-test-hooks` and the `just e2e-coverage`/`just ui-coverage`
lints (ci/e2e-coverage.py, ci/ui-coverage.py) run next to this script in the job; the quarantine checks join in M2.B1.
"""
import fnmatch
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

from e2e_acs import block_end

ROOT = Path(__file__).resolve().parent.parent
RETRIES_TOML = re.compile(r"^\s*retries\s*=\s*(.+?)\s*(#.*)?$")
RETRIES_FLAG = re.compile(r"--retries\b|\bNEXTEST_RETRIES\b")
# The checker itself and ci-lint name the flag in order to forbid it.
FLAG_EXEMPT = {"ci/test-policy.py", "ci/ci-lint.py"}
# A mode whose owner digit lacks the write bit (0o555, 0o500, 0o000, 0o444, 0o1555), or a read-only flag.
READ_ONLY = re.compile(r"from_mode\(\s*0o[0-7]?[0145][0-7]{2}\s*\)|set_readonly\(\s*true\s*\)")
ROOT_CHECK = re.compile(r"\bis_root\b|\bgeteuid\b|\bgetuid\b")
DURATION = r"(?:std::time::)?Duration::from_(secs|millis)\(\s*([\d_]+)\s*\)"
LONG_SLEEP = re.compile(rf"sleep\(\s*{DURATION}")
DURATION_CONST = re.compile(rf"\bconst\s+([A-Z][A-Z0-9_]*)\s*:\s*(?:std::time::)?Duration\s*=\s*{DURATION}")
SLEEP_NAMED = re.compile(r"sleep\(\s*([A-Z][A-Z0-9_]*)\s*\)")
AFFECTED_AREA = re.compile(r"\bint\[([\w-]+)\]=1")
HARNESS_TABLE = Path("crates/zookeepr/src/agent/harness.rs")
HARNESS_ROW = re.compile(r"^\s*(\w+) = \w+::SPEC,", re.M)
HARNESS_IDS = re.compile(r'\bkey:\s*"([^"]+)"|\bapp_ids:\s*&\[([^\]]*)\]')
# The core's harness module, and where the app says how each looks (its tabs' icon table, its skill rows' icons).
HARNESS_OWNERS = (
    "crates/zookeepr/src/agent/",
    "crates/zookeepr-app/src/vm/tabs.rs",
    "crates/zookeepr-app/src/vm/tabs/harness.rs",
    "crates/zookeepr-app/src/vm/skills.rs",
)


def millis(unit: str, num: str) -> int:
    return int(num.replace("_", "")) * (1000 if unit == "secs" else 1)


def exempt(lines: list[str], i: int, tag: str) -> bool:
    """`// <tag>: <reason>` on line i (0-based) or the line above."""
    pat = re.compile(rf"//\s*{tag}:\s*\S")
    return bool(pat.search(lines[i]) or (i > 0 and pat.search(lines[i - 1])))


def unit_tier_files(root: Path, metadata: dict) -> list[Path]:
    files = sorted(root.glob("crates/*/src/**/*.rs"))
    for _, src in fast_targets(metadata):
        files.append(src)
        if src.with_suffix("").is_dir():
            files += sorted(src.with_suffix("").rglob("*.rs"))
    return files


def check_unit_root_safe(root: Path, files: list[Path]) -> list[str]:
    problems = []
    for path in files:
        if not path.is_file():
            continue
        text = path.read_text(encoding="utf-8")
        if not READ_ONLY.search(text) or ROOT_CHECK.search(text):
            continue
        lines = text.splitlines()
        for i, line in enumerate(lines):
            if READ_ONLY.search(line) and not exempt(lines, i, "root-safe"):
                problems.append(
                    f"unit-root-safe: {path.relative_to(root)}:{i + 1}: makes IO fail through permission bits, which "
                    "root ignores (CI runs unit tests as root): put a file where the dir belongs or inject the error; "
                    "else guard with is_root()")
    return problems


def test_sources(root: Path) -> list[Path]:
    return sorted(set(root.glob("crates/*/tests/**/*.rs")) | set(root.glob("crates/*/src/**/*.rs")))


# Hide comments and strings before counting braces, keeping offsets and newlines for diagnostics. Raw Rust strings
# can contain quotes and braces; character literals must not consume lifetime annotations.
RUST_NONCODE = re.compile(
    r'//[^\n]*|/\*[\s\S]*?\*/|(?:br|r)(?P<hash>#{0,255})"[\s\S]*?"(?P=hash)'
    r'|b?"(?:\\.|[^"\\])*"|b?\'(?:\\.|[^\'\\\n])\''
)
INLINE_TEST = re.compile(
    r'#\[\s*(?:cfg\s*\(\s*test\s*\)|test)\s*\]'
    r'(?:\s|#\[[^\]]*\])*'
    r'(?:pub(?:\([^)]*\))?\s+)?(?:mod\s+\w+\s*\{|(?:async\s+)?fn\s+\w+\s*'
    r'(?:<[^{};]*>)?\s*\([^{};]*\)[^{};]*\{)'
)


def inline_test_ranges(text: str) -> list[tuple[int, int]]:
    masked = RUST_NONCODE.sub(lambda m: re.sub(r"[^\n]", " ", m.group()), text)
    return [(m.start(), block_end(masked, m.end() - 1)) for m in INLINE_TEST.finditer(masked)]


def is_test_file(rel: Path) -> bool:
    return "tests" in rel.parts or rel.parts[1] == "zookeepr-testkit" or \
        rel.name == "tests.rs" or rel.name.endswith("_tests.rs")


def harness_name_patterns(root: Path) -> list[re.Pattern]:
    """What names a harness, read from the core's table, so that a new harness is covered."""
    table = root / HARNESS_TABLE
    variants = HARNESS_ROW.findall(table.read_text(encoding="utf-8"))
    ids = set()
    for spec in sorted(table.with_suffix("").glob("*.rs")):
        for key, apps in HARNESS_IDS.findall(spec.read_text(encoding="utf-8")):
            ids.update([key] if key else re.findall(r'"([^"]+)"', apps))
    if not variants or not ids:
        return []
    name = rf'"(?:{"|".join(map(re.escape, sorted(ids)))})"'
    return [
        re.compile(rf"\bHarness::(?:{'|'.join(variants)})\b"),
        # Compared: `== "x"`, `!= Some("x")`, `"x" ==`.
        re.compile(rf"[=!]=\s*(?:Some\()?&?{name}|{name}\)?\s*[=!]="),
        # Matched: `"x" =>`, `Some("x") | …`, `… | "x"`, `matches!(…, "x")`.
        re.compile(rf"{name}\)*\s*(?:=>|\|(?!\|))|(?<!\|)\|\s*(?:Some\()?{name}|\bmatches!\([^;]*?{name}"),
        re.compile(rf"\b(?:eq|eq_ignore_ascii_case|starts_with|ends_with|contains)\(\s*&?{name}\s*\)"),
    ]


def check_harness_names(root: Path, files: list[Path]) -> list[str]:
    patterns = harness_name_patterns(root)
    if not patterns:
        return [f"harness-names: {HARNESS_TABLE}: no harness found in the table: update this rule with it"]
    problems = []
    for path in files:
        rel = path.relative_to(root)
        if is_test_file(rel) or rel.as_posix().startswith(HARNESS_OWNERS):
            continue
        text = path.read_text(encoding="utf-8")
        # Comments may name harnesses; strings stay, offsets too.
        code = RUST_NONCODE.sub(
            lambda m: re.sub(r"[^\n]", " ", m.group()) if m.group().startswith(("//", "/*")) else m.group(), text)
        tests = inline_test_ranges(text)
        lines = text.splitlines()
        found = {code.count("\n", 0, m.start()) for pattern in patterns for m in pattern.finditer(code)
                 if not any(start <= m.start() < end for start, end in tests)}
        problems += [
            f"harness-names: {rel.as_posix()}:{i + 1}: names a harness: ask its `agent::harness::Spec` for the fact "
            "(add it there if it is missing); the app shows harnesses through `vm::tabs::Harness` (skill "
            "zk-add-harness)"
            for i in sorted(found) if not exempt(lines, i, "harness-name")
        ]
    return problems


def check_no_long_sleep(root: Path, files: list[Path]) -> list[str]:
    problems = []
    for path in files:
        text = path.read_text(encoding="utf-8")
        consts = {name: millis(unit, num) for name, unit, num in DURATION_CONST.findall(text)}
        lines = text.splitlines(keepends=True)
        rel = path.relative_to(root)
        full_test = is_test_file(rel)
        ranges = [] if full_test else inline_test_ranges(text)
        offset = 0
        for i, line in enumerate(lines):
            found = [(m.start(), millis(*m.groups())) for m in LONG_SLEEP.finditer(line)]
            found += [(m.start(), consts[m.group(1)]) for m in SLEEP_NAMED.finditer(line) if m.group(1) in consts]
            for pos, ms in found:
                in_test = full_test or any(start <= offset + pos < end for start, end in ranges)
                if in_test and ms > 100 and not exempt(lines, i, "sleep"):
                    problems.append(
                        f"no-long-sleep: {path.relative_to(root)}:{i + 1}: sleeps {ms} ms (over 100 ms): advance the "
                        "injected clock or wait for the event (AGENTS.md Tests)")
            offset += len(line)
    return problems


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


def check_test_areas(root: Path, metadata: dict) -> list[str]:
    targets = {t["name"] for pkg in metadata["packages"] for t in pkg["targets"] if "test" in t["kind"]}
    problems, declared, in_area = [], set(), set()
    for i, line in enumerate((root / "ci/test-areas.txt").read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        name, *patterns = line.split()
        where = f"test-areas: ci/test-areas.txt:{i}: `{name}`"
        if name in declared:
            problems.append(f"{where} is declared twice (the justfile keeps the last line): merge the lines")
        declared.add(name)
        if not patterns:
            problems.append(f"{where} names no target: add one or delete the line")
        for pattern in patterns:
            # The justfile turns a pattern into a regex by replacing `*` alone.
            found = fnmatch.filter(targets, pattern) if re.fullmatch(r"[a-z0-9_*]+", pattern) else []
            if not found:
                problems.append(f"{where}: `{pattern}` matches no test target: fix the name or delete it")
            if not name.startswith("INT-"):
                in_area.update(found)
    for target in sorted(targets - in_area):
        if not target.startswith(("fast_", "e2e_")) and target != "ui":
            problems.append(
                f"test-areas: test target `{target}` is in no area of ci/test-areas.txt, so `just test-affected` never "
                "picks it: add it to one")
    for name in sorted(set(AFFECTED_AREA.findall((root / "ci/affected.sh").read_text(encoding="utf-8"))) - declared - {"all"}):
        problems.append(f"test-areas: ci/affected.sh picks `{name}`, which ci/test-areas.txt does not declare")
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

        src = root / "crates/a/src"
        src.mkdir(parents=True)
        (src / "chmod.rs").write_text("fn t() {\n    set_permissions(p, Permissions::from_mode(0o555));\n}\n")
        (src / "guarded.rs").write_text("fn t() {\n    if is_root() { return; }\n    from_mode(0o000);\n}\n")
        (src / "private.rs").write_text("fn t() {\n    from_mode(0o600);\n    from_mode(0o700);\n}\n")
        (src / "readonly.rs").write_text("fn t() {\n    // root-safe: only reads the mode back\n"
                                         "    perms.set_readonly(true);\n    perms.set_readonly(true);\n}\n")
        (tests / "fast_ok/sub.rs").write_text("fn f() { from_mode(0o1500); }\n")
        got = check_unit_root_safe(root, unit_tier_files(root, meta))
        where = sorted(re.search(r"(\S+:\d+):", p).group(1) for p in got)
        want = ["crates/a/src/chmod.rs:2", "crates/a/src/readonly.rs:4", "crates/a/tests/fast_ok/sub.rs:1"]
        if where != want:
            failures.append(f"unit-root-safe flagged {where}, expected {want}")

        (src / "x_tests.rs").write_text("fn t() {\n    sleep(Duration::from_millis(100));\n"
                                        "    thread::sleep(Duration::from_millis(1_500));\n}\n")
        (src / "prod.rs").write_text(
            "fn backoff() { sleep(Duration::from_secs(5)); }\n"
            "#[cfg(test)]\nmod tests {\n"
            "    fn helper() { let s = \"}\"; sleep(Duration::from_secs(1)); }\n"
            "}\n"
            "#[test]\nfn inline_test() {\n"
            "    thread::sleep(Duration::from_millis(101));\n}\n"
            "fn backoff_again() { sleep(Duration::from_secs(5)); } #[test] fn short() { sleep(Duration::from_millis(1)); }\n"
            "// #[test] fn fake() { sleep(Duration::from_secs(5)); }\n"
        )
        (tests / "int_wait.rs").write_text("fn t() {\n    // sleep: bounds an orphaned helper\n"
                                           "    std::thread::sleep(std::time::Duration::from_secs(60));\n"
                                           "    sleep(Duration::from_secs(1));\n}\n"
                                           "const SETTLE: Duration = Duration::from_millis(1800);\n"
                                           "const TICK: Duration = Duration::from_millis(20);\n"
                                           "fn u() {\n    thread::sleep(SETTLE);\n    thread::sleep(TICK);\n}\n")
        got = check_no_long_sleep(root, test_sources(root))
        where = sorted(re.search(r"(\S+:\d+):", p).group(1) for p in got)
        want = ["crates/a/src/prod.rs:4", "crates/a/src/prod.rs:8", "crates/a/src/x_tests.rs:3",
                "crates/a/tests/int_wait.rs:4", "crates/a/tests/int_wait.rs:9"]
        if where != want:
            failures.append(f"no-long-sleep flagged {where}, expected {want}")

        areas = root / "ci/test-areas.txt"
        (root / "ci/affected.sh").write_text("int[core]=1; int[INT-07]=1\n")
        meta = {"packages": [{"targets": [target("cli_a"), target("cli_b"), target("lonely"), target("fast_x"),
                                          target("e2e_x"), target("ui"), target("not_a_test", "lib")]}]}
        areas.write_text("# comment\ncore cli_* lonely\nINT-07 fast_x\n")
        if got := check_test_areas(root, meta):
            failures.append(f"a complete area map reported {got}")
        # A target in no area: a named suite does not count.
        areas.write_text("core cli_*\nINT-07 lonely\n")
        got = check_test_areas(root, meta)
        if len(got) != 1 or "`lonely` is in no area" not in got[0]:
            failures.append(f"a target in no area: got {got}")
        # A name that resolves to no target, in an area, a suite and ci/affected.sh.
        areas.write_text("core cli_* lonely gone\nINT-09 old_*\n")
        got = check_test_areas(root, meta)
        want = ["`gone` matches no test target", "`old_*` matches no test target", "picks `INT-07`"]
        if len(got) != len(want) or not all(w in p for w, p in zip(want, got)):
            failures.append(f"unresolved names: got {got}")
        table = root / HARNESS_TABLE
        table.with_suffix("").mkdir(parents=True)
        table.write_text("table! {\n    Claude = claude::SPEC,\n    Omp = omp::SPEC,\n}\n")
        (table.with_suffix("") / "claude.rs").write_text('key: "claude",\napp_ids: &["claude-code"],\n')
        (table.with_suffix("") / "omp.rs").write_text('key: "omp",\napp_ids: &["omp", "oh-my-pi"],\n')
        seeded = root / "crates/zookeepr/src/ipc/seeded.rs"
        seeded.parent.mkdir(parents=True)
        seeded.write_text(
            'fn a(h: Harness) { if h == Harness::Claude {} }\n'
            'fn b(k: &str) { if k != "omp" {} }\n'
            'fn c(k: Option<&str>) { if k == Some("claude") {} }\n'
            'fn d(a: &str) -> u8 { match a { "claude-code" => 1, _ => 0 } }\n'
            'fn e(a: &str) -> bool { matches!(a, "x" | "oh-my-pi") }\n'
            'fn f(a: &str) -> bool { a.starts_with("claude") }\n'
            '// Claude: Harness::Claude, "omp" == x\n'
            '/* "claude" => */ fn g() -> (&\'static str, Provider) { ("claude", Provider::Claude) }\n'
            'fn h(t: Target) -> &\'static str { match t { Target::Claude => "claude", _ => "omp" } }\n'
            '// harness-name: a usage provider, not a harness\n'
            'fn i(p: &str) -> bool { p == "claude" }\n'
            '#[cfg(test)]\nmod tests {\n    fn t() { let h = Harness::Omp; }\n}\n'
            'fn j(s: Harness) { let _ = (s, Harness::Omp); }\n'
        )
        (root / "crates/zookeepr/src/ipc/seeded_tests.rs").write_text("fn t() { let h = Harness::Claude; }\n")
        (table.with_suffix("") / "claude_launch.rs").write_text("fn f() { let h = Harness::Claude; }\n")
        app = root / "crates/zookeepr-app/src/vm"
        (app / "tabs").mkdir(parents=True)
        (app / "tabs.rs").write_text("fn t() { let h = Harness::Claude; }\n")
        (app / "tabs/harness.rs").write_text("fn t() { let h = Harness::Omp; }\n")
        (app / "jump.rs").write_text("fn t() { let h = Harness::Omp; }\n")
        got = check_harness_names(root, test_sources(root))
        where = sorted(re.search(r"(\S+:\d+):", p).group(1) for p in got)
        want = ["crates/zookeepr-app/src/vm/jump.rs:1"]
        want += [f"crates/zookeepr/src/ipc/seeded.rs:{n}" for n in (1, 16, 2, 3, 4, 5, 6)]
        if where != want:
            failures.append(f"harness-names flagged {where}, expected {want}")
        table.write_text("pub enum Harness {}\n")
        got = check_harness_names(root, test_sources(root))
        if len(got) != 1 or "no harness found" not in got[0]:
            failures.append(f"harness-names with an unreadable table: got {got}")
    for f in failures:
        print(f"test-policy: selftest: {f}", file=sys.stderr)
    if failures:
        return 1
    print("test-policy: selftest ok")
    return 0


def main() -> int:
    if "--selftest" in sys.argv[1:]:
        return selftest()
    metadata = cargo_metadata(ROOT)
    problems = check_no_retries(ROOT) + check_fast_no_testkit(metadata)
    problems += check_unit_root_safe(ROOT, unit_tier_files(ROOT, metadata))
    problems += check_no_long_sleep(ROOT, test_sources(ROOT))
    problems += check_test_areas(ROOT, metadata)
    problems += check_harness_names(ROOT, test_sources(ROOT))
    for p in problems:
        print(f"test-policy: {p}", file=sys.stderr)
    if problems:
        print(f"test-policy: {len(problems)} problem(s)", file=sys.stderr)
        return 1
    print("test-policy: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
