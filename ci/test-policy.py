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
                   matches a target; the targets ci/affected.py reads from the manifests are cargo's
  harness-names    no production Rust source names a harness of the core's table (`Harness::Claude`, `Icon::Claude`, its
                   key or OSC 7501 app id compared or matched as a string, its quick launch `tab.new_claude`, a list of
                   names) outside the two tables (HARNESS_OWNERS): other code asks the harness's `Spec`, or its row in
                   the app, for the fact it needs. Every row of the app's table is a harness the core supports, by the
                   core's name and in its order, with its mark in `assets/icons/`
  silent-skip      a skip is not a pass (testing/E2E.md §2.7): no bare `return` in a test (`#[test]`, `zk_journey!`),
                   closures included, and no hand-printed "skipped" message: a test that lacks a capability ends
                   with `return zookeepr_testkit::skip_without(cap, why)`
  defaulted-assert no test asserts over a value `unwrap_or_default()` may have emptied: fed to `.all(` or to a negated
                   `contains`, a missing value passes
  agent-commands   every action of the app (`ACTIONS` in ui/actions.rs) has its line in ci/agent-commands.txt: the CLI
                   command an agent uses for it, which the guide names, or why there is none (AGENTS.md)
  one-look         what the app says uses one word for one thing (`[words] avoid` in ui-spec.toml), and a colour as a
                   number, the yellow of a waiting agent, the plug of a lost connection and a button's frame stand only
                   in the files that own them (DECISIONS "One look for one thing"). The set of signs is closed:
                   the app draws those of `[signs]` in the spec, and no dot of its own
  site-demo        the window on the website (site/demo*) uses the app's words, colours, lengths and signs: the table of
                   demo-words.js, the variables of the style sheets and the names of the signs are compared with the spec
  whose-path       no source of the core looks at a path of a repository by itself, only through `files::here`, which asks no
                   other computer for a link's sake; whose paths the other files look at is in ci/whose_path.py
  front-door       in the root of the window (ui/root) the keyboard moves only through ui/root/keyboard.rs, and a task, a timer or
                   a deferred turn reaches the root only by `by_itself`, so that what it brings asks whether something is
                   his (`RootView::has_his`). Only what hears him says that he does something (`by_hand`): whatever says
                   nothing is taken for what comes by itself. What he did a moment ago says so
  Exceptions sit on the line or the line above, with a reason: `// root-safe: <reason>`, `// sleep: <reason>`,
  `// harness-name: <reason>`, `// not-a-skip: <reason>`, `// defaulted: <reason>`, `// one-look: <reason>`,
  `// whose-path: <reason>`, `// his-hand: <reason>`.
The testkit boundary rule (`just boundary-check`), `just no-test-hooks` and the `just e2e-coverage`/`just ui-coverage`
lints (ci/e2e-coverage.py, ci/ui-coverage.py) run next to this script in the job; the quarantine checks join in M2.B1.
"""
import fnmatch
import json
import re
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

import affected
import whose_path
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
ACTIONS = "crates/zookeepr-app/src/ui/actions.rs"
ACTION_DEF = re.compile(r'^    def\(\s*(?:"([^"]+)"|([\w:]+))', re.M)
AGENT_COMMANDS = "ci/agent-commands.txt"
GUIDE = "crates/zookeepr/src/skill/GUIDE.md"
HARNESS_TABLE = Path("crates/zookeepr/src/agent/harness.rs")
HARNESS_ROW = re.compile(r"^\s*(\w+) = \w+::SPEC,", re.M)
HARNESS_IDS = re.compile(r'\bkey:\s*"([^"]+)"|\bapp_ids:\s*&\[([^\]]*)\]')
HARNESS_FACTS = re.compile(r'^    (key|name|retired): (?:"([^"]+)"|(\w+))', re.M)
# The app's table: how each harness looks.
APP_HARNESSES = Path("crates/zookeepr-app/src/vm/tabs/harness.rs")
APP_HARNESS_ROW = re.compile(r'^\s*(\w+) = "([^"]+)", "([^"]+)", skill \w+, keys \[', re.M)
APP_ICONS = Path("crates/zookeepr-app/assets/icons")
HARNESS_OWNERS = (
    HARNESS_TABLE.as_posix(),
    HARNESS_TABLE.with_suffix("").as_posix() + "/",
    APP_HARNESSES.as_posix(),
)


# A test body, from its opening brace: a `#[test]` function (in a macro too) or a journey macro.
TEST_BODY = re.compile(
    r'#\[\s*test\s*\](?:\s|#\[[^\]]*\])*(?:pub(?:\([^)]*\))?\s+)?fn\s+\$?\w+\s*\([^)]*\)[^{;]*\{'
    r'|\bzk_journey!\s*\{'
)
BARE_RETURN = re.compile(r"\breturn\b\s*(?:;|,|\}|\(\s*\)|Ok\(\(\)\))")
HAND_SKIP = re.compile(r'\b(?:e?println!\(|writeln!\([^,"]+,)\s*"[^"\n]*\bskipp?(?:ed|ing)?\b', re.I)
DEFAULTED = "unwrap_or_default()"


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
    keys = "|".join(re.escape(facts["key"]) for facts in core_harnesses(root))
    shown = "|".join(re.escape(facts["name"]) for facts in core_harnesses(root))
    return [
        re.compile(rf"\b(?:Harness|Icon)::(?:{'|'.join(variants)})\b"),
        re.compile(rf'"tab\.new_(?:{keys})"'),
        # Two names in one text: a list of the harnesses.
        re.compile(rf'"[^"\n]*\b(?:{shown}), (?:{shown})\b'),
        # Compared: `== "x"`, `!= Some("x")`, `"x" ==`.
        re.compile(rf"[=!]=\s*(?:Some\()?&?{name}|{name}\)?\s*[=!]="),
        # Matched: `"x" =>`, `Some("x") | …`, `… | "x"`, `matches!(…, "x")`.
        re.compile(rf"{name}\)*\s*(?:=>|\|(?!\|))|(?<!\|)\|\s*(?:Some\()?{name}|\bmatches!\([^;]*?{name}"),
        re.compile(rf"\b(?:eq|eq_ignore_ascii_case|starts_with|ends_with|contains)\(\s*&?{name}\s*\)"),
    ]


def core_harnesses(root: Path) -> list[dict]:
    """The facts `key`, `name` and `retired` of each entry of the core's table, in its order; of the test one too."""
    table = root / HARNESS_TABLE
    rows = re.findall(r"^\s*\w+ = (\w+)::SPEC,", table.read_text(encoding="utf-8"), re.M)
    specs = [(table.with_suffix("") / f"{row}.rs").read_text(encoding="utf-8") for row in rows]
    return [{fact: text or word for fact, text, word in HARNESS_FACTS.findall(spec)} for spec in specs]


def check_app_harnesses(root: Path) -> list[str]:
    """The app's rows against the core's table: what both say is the same."""
    where = f"harness-names: {APP_HARNESSES}"
    supported = [(h["key"], h["name"]) for h in core_harnesses(root) if h.get("retired") == "false"]
    rows = APP_HARNESS_ROW.findall((root / APP_HARNESSES).read_text(encoding="utf-8"))
    if not rows:
        return [f"{where}: no row found in the table: update this rule with it"]
    problems = [
        f"{where}: the row `{variant}` is `{key}`, \"{name}\", which is no harness the core supports by that name: name it "
        "as its `Spec` does, or take the row out (skill zk-add-harness)"
        for variant, key, name in rows if (key, name) not in supported
    ]
    known = [(key, name) for _, key, name in rows if (key, name) in supported]
    if known != [row for row in supported if row in known]:
        problems.append(f"{where}: the rows are not in the order of {HARNESS_TABLE}")
    problems += [f"{where}: `{key}` has no mark {APP_ICONS}/{key}.svg" for _, key, _ in rows
                 if not (root / APP_ICONS / f"{key}.svg").is_file()]
    return problems


def check_harness_names(root: Path, files: list[Path]) -> list[str]:
    patterns = harness_name_patterns(root)
    if not patterns:
        return [f"harness-names: {HARNESS_TABLE}: no harness found in the table: update this rule with it"]
    problems = check_app_harnesses(root)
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
            "(add it there if it is missing); the app takes it from the table of `vm::tabs::Harness` (skill "
            "zk-add-harness)"
            for i in sorted(found) if not exempt(lines, i, "harness-name")
        ]
    return problems


def test_code(root: Path, path: Path) -> tuple[str, str, list[tuple[int, int]]]:
    """(source without comments, that with strings blanked too, the ranges that are test code). Offsets are kept."""
    text = path.read_text(encoding="utf-8")
    blank = lambda m: re.sub(r"[^\n]", " ", m.group())  # noqa: E731
    code = RUST_NONCODE.sub(lambda m: blank(m) if m.group().startswith(("//", "/*")) else m.group(), text)
    ranges = [(0, len(text))] if is_test_file(path.relative_to(root)) else inline_test_ranges(text)
    return code, RUST_NONCODE.sub(blank, text), ranges


def check_silent_skip(root: Path, files: list[Path]) -> list[str]:
    problems = []
    for path in files:
        code, masked, ranges = test_code(root, path)
        if not ranges:
            continue
        lines = path.read_text(encoding="utf-8").splitlines()
        found = {}
        for body in TEST_BODY.finditer(masked):
            start = body.end() - 1
            for m in BARE_RETURN.finditer(masked, start, block_end(masked, start)):
                found[m.start()] = "returns early and passes"
        for m in HAND_SKIP.finditer(code):
            found[m.start()] = "prints its own skip and passes"
        for pos, what in sorted(found.items()):
            i = masked.count("\n", 0, pos)
            if any(start <= pos < end for start, end in ranges) and not exempt(lines, i, "not-a-skip"):
                problems.append(
                    f"silent-skip: {path.relative_to(root).as_posix()}:{i + 1}: a test {what}: for a missing "
                    "capability end with `return zookeepr_testkit::skip_without(cap, why)`; else state why it is "
                    "none in `// not-a-skip: <reason>`")
    return problems


def scope_end(masked: str, pos: int) -> int:
    """The end of the block that encloses `pos`."""
    depth = 0
    for i in range(pos, len(masked)):
        if masked[i] == "{":
            depth += 1
        elif masked[i] == "}":
            if depth == 0:
                return i
            depth -= 1
    return len(masked)


def check_defaulted_assert(root: Path, files: list[Path]) -> list[str]:
    problems = []
    for path in files:
        _, masked, ranges = test_code(root, path)
        if not ranges or DEFAULTED not in masked:
            continue
        lines = path.read_text(encoding="utf-8").splitlines()
        found = set()
        # In one expression: `x.unwrap_or_default().iter().all(…)`, `!x.unwrap_or_default().contains(…)`.
        for m in re.finditer(r"unwrap_or_default\(\)[^;{}]*?\.all\(", masked):
            found.add(m.start())
        for m in re.finditer(r"!\s*(?:[\w.\[\]\s]|\([^()]*\))*unwrap_or_default\(\)\s*\.\s*contains\(", masked):
            found.add(m.start())
        # Through a binding, within its block.
        for let in re.finditer(r"\blet\s+(?:mut\s+)?(\w+)\b[^;]*?unwrap_or_default\(\)[^;]*;", masked):
            name, calls = let.group(1), r"(?:\s*\.\s*\w+\([^()]*\))*\s*\."
            use = re.compile(rf"(?<![.\w]){name}\b{calls}all\(|!\s*{name}\b{calls}contains\(")
            found.update(m.start() for m in use.finditer(masked, let.end(), scope_end(masked, let.end())))
        for pos in sorted(found):
            i = masked.count("\n", 0, pos)
            if any(start <= pos < end for start, end in ranges) and not exempt(lines, i, "defaulted"):
                problems.append(
                    f"defaulted-assert: {path.relative_to(root).as_posix()}:{i + 1}: asserts over a value "
                    "`unwrap_or_default()` may have emptied, so a missing one passes: `expect` it (and check it is "
                    "not empty)")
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
                f"test-areas: test target `{target}` is in no area of ci/test-areas.txt, so `just test-int <area>` "
                "never runs it: add it to one")
    return problems


def check_affected_targets(root: Path, metadata: dict) -> list[str]:
    cargo = {(Path(t["src_path"]).relative_to(root).as_posix(), t["name"])
             for pkg in metadata["packages"] for t in pkg["targets"] if "test" in t["kind"]}
    wrong = cargo ^ {(src, name) for src, _, name in affected.test_targets(root)}
    return [f"test-areas: ci/affected.py and cargo disagree on the test target `{name}` ({src})" for src, name in sorted(wrong)]


def check_agent_commands(root: Path) -> list[str]:
    source = (root / ACTIONS).read_text(encoding="utf-8")
    guide = (root / GUIDE).read_text(encoding="utf-8").splitlines()

    def named(name: str) -> str:
        # A constant of the table's file, or `crate::a::b::NAME` of another one; one that is not found stays as written.
        *path, last = name.split("::")
        file = root / "crates/zookeepr-app/src" / ("/".join(path[1:]) + ".rs")
        text = file.read_text(encoding="utf-8") if path and file.is_file() else source
        found = re.search(rf'\bconst {last}: &str = "([^"]+)";', text)
        return found.group(1) if found else name

    actions = [text or named(name) for text, name in ACTION_DEF.findall(source)]
    if "tabs::ACTIONS" in source:
        # The quick launches of the app's harness table: one line for all of them.
        actions.append("tab.new_<agent>")
    problems, listed = [], set()
    if not actions:
        problems.append(f"agent-commands: no action found in {ACTIONS}: the rule has to follow the table")
    for i, line in enumerate((root / AGENT_COMMANDS).read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        where = f"agent-commands: {AGENT_COMMANDS}:{i}"
        entry = re.fullmatch(r"(\S+) ([=-]) (\S.*)", line)
        if not entry:
            problems.append(f"{where}: write `<action> = <noun> [<verb>]` or `<action> - <reason>`")
            continue
        action, kind, what = entry.groups()
        if action not in actions or action in listed:
            problems.append(f"{where}: `{action}` is no action of the app, or stands here twice: delete the line")
        listed.add(action)
        noun, _, verb = what.partition(" ")
        if kind == "=" and not any(f"zookeepr {noun}" in told and verb in told for told in guide):
            problems.append(f"{where}: the guide ({GUIDE}) names no `zookeepr {what}`")
    for action in actions:
        if action not in listed:
            problems.append(
                f"agent-commands: agents cannot do `{action}`: give it a CLI command and its line in {AGENT_COMMANDS}, "
                "or say there why not")
    return problems

# One look for one thing (DECISIONS "One look for one thing"). What the app says is checked against `[words]` of the
# spec; a colour, a sign and a button's frame come from the one file that has them.
LOOK_APP = "crates/zookeepr-app/src"
LOOK_SPEC = "docs/ui/ui-spec.toml"
LOOK_RULES = [
    # (what, the pattern, the files that may, what to do instead)
    ("a colour as a number", re.compile(r"\bColor::hex\(\s*0x|\brgb\(\s*0x"),
     {"ui/theme.rs", "ui/files/look.rs", "ui/icon_picker.rs"}, "take it from `ui::theme` or, for code, `ui::files::look`"),
    ("the yellow of an agent that waits", re.compile(r"\bBLOCKED\.color\b"),
     {"ui/theme.rs", "ui/files/look.rs", "ui/status.rs", "ui/rail.rs", "ui/usage_popover.rs", "ui/tabs.rs",
      "ui/projects/cells.rs"},
     "yellow is an agent that waits and usage from 80 %; use `theme::FG` or, for what failed, `theme::ERROR`"),
    ("the plug of a lost connection", re.compile(r"\bIcon::Disconnected\b"),
     {"ui/root/bar.rs", "icons.rs"}, "give the bar a `vm::sign::Sign`"),
    ("the grey of a button that cannot do anything now", re.compile(r"\btheme::DISABLED\b"),
     {"ui/button.rs"}, "draw it with `ui::button::off`"),
    ("a dot of its own", re.compile(r"\.rounded_full\(\)"),
     {"ui/files/rows.rs", "ui/icon_picker.rs", "ui/rail.rs"},
     "the set of signs is closed: draw one the app has, or show the user a picture and wait for his yes"),
]
LOOK_ICONS = f"{LOOK_APP}/icons.rs"
LOOK_ICON = re.compile(r'^\s+\w+ = "([a-z_]+)"', re.MULTILINE)
LOOK_BUTTON = re.compile(r"\.role\(Role::Button\)(?:(?!;)[\s\S])*?\.hairline_frame\(")


def check_one_look(root: Path) -> list[str]:
    app = root / LOOK_APP
    spec = tomllib.loads((root / LOOK_SPEC).read_text(encoding="utf-8"))
    words = spec.get("words", {}).get("avoid", [])
    if not words:
        return [f"one-look: {LOOK_SPEC}: `[words] avoid` is empty or gone: update this rule with it"]
    words = [(re.compile(pattern), say) for pattern, say in words]
    signs = set(spec.get("signs", {}).get("drawn", []))
    icons = set(LOOK_ICON.findall((root / LOOK_ICONS).read_text(encoding="utf-8")))
    if not icons:
        return [f"one-look: no sign found in {LOOK_ICONS}: the rule has to follow the table"]
    problems = [f"one-look: {LOOK_ICONS}: the sign `{sign}` is new: show the user a picture, and with his yes put it into "
                f"`[signs]` of {LOOK_SPEC}" for sign in sorted(icons - signs)]
    problems += [f"one-look: {LOOK_SPEC}: `[signs]` names `{sign}`, which is gone: delete it"
                 for sign in sorted(signs - icons)]
    for path in sorted(app.rglob("*.rs")):
        rel = path.relative_to(app).as_posix()
        _, bare, tests = test_code(root, path)
        source = path.read_text(encoding="utf-8")
        lines = source.splitlines()
        found = []
        for what, pattern, may, instead in LOOK_RULES:
            if rel not in may:
                found += [(m.start(), f"{what}: {instead}") for m in pattern.finditer(bare)]
        if rel != "ui/button.rs":
            found += [(m.start(), "a button with a frame of its own: draw it with `ui::button::button`")
                      for m in LOOK_BUTTON.finditer(bare)]
        for m in RUST_NONCODE.finditer(source):
            text = m.group().lstrip("r#").strip('"#')
            # A comment or a character; a key, an id or a word of the protocol is not read by the user.
            if m.group().startswith(("/", "'", "b")) or " " not in text and not text[:1].isupper():
                continue
            found += [(m.start(), f"{hit.group(0)!r} in {text[:60]!r}: {say} (`[words]` in {LOOK_SPEC})")
                      for pattern, say in words if (hit := pattern.search(text))]
        for at, why in found:
            line = source.count("\n", 0, at)
            if any(start <= at < end for start, end in tests) or exempt(lines, line, "one-look"):
                continue
            problems.append(f"one-look: {LOOK_APP}/{rel}:{line + 1}: {why}")
    return problems


# What may move the front of the window, and where that stands (DECISIONS "What he does meanwhile stays").
DOOR = "crates/zookeepr-app/src/ui/root"
DOOR_RULES = [
    (re.compile(r"\bwindow\s*\.focus\(|\bmirrors\s*\.focus\("), ("keyboard.rs", "mirrors.rs"),
     "moves the keyboard: use `focus_shown`, `refocus` or `focus_opened`"),
    (re.compile(r"\bfront\s*\.(?:by_hand|since\w*)\b"), ("front.rs",), "goes around the door: ask `may_come` or `may_ask`"),
    (re.compile(r"\b(?:this|root)\s*\.update(?:_in)?\(\s*cx,"), (),
     "may run in the moment he does something: use `by_itself` or `by_itself_in`"),
    # What hears him: the keys, the pointer, and in front.rs what comes from outside the window.
    (re.compile(r"\.by_hand\("), ("front.rs", "keyboard.rs", "keys.rs", "render.rs"), "says that he does something"),
    (re.compile(r"\.as_his\("), (), "says that he did it"),
]


def check_front_door(root: Path) -> list[str]:
    door = root / DOOR
    problems = []
    for path in sorted(door.rglob("*.rs")):
        rel = path.relative_to(door).as_posix()
        _, bare, tests = test_code(root, path)
        source = path.read_text(encoding="utf-8")
        lines = source.splitlines()
        for pattern, may, why in DOOR_RULES:
            for m in pattern.finditer(bare):
                line = source.count("\n", 0, m.start())
                if rel in may or any(a <= m.start() < b for a, b in tests) or exempt(lines, line, "his-hand"):
                    continue
                problems.append(f"front-door: {DOOR}/{rel}:{line + 1}: {why}, or give the reason after `// his-hand:`")
    return problems


# The website's window follows the app (AGENTS.md "the website and its demo follow the app"). What can be compared without
# drawing it: its words, colours, lengths and signs, each by the name it has in the spec. Not where things stand.
SITE = "site"
# What the website's window has already and the spec only gets with a branch that is not in yet. What the spec has by now is a
# problem here, so that the list ends empty.
SITE_AWAITED: set[str] = set()
SITE_WORDS = re.compile(r"^Demo\.words = (\{.*?^\});", re.MULTILINE | re.DOTALL)
SITE_LENGTH = re.compile(r"--([a-z][a-z-]*): (\d+)px;")
SITE_COLOUR = re.compile(r"--([a-z][a-z-]*): (#[0-9a-f]{3,6});")
SITE_HEX = re.compile(r"#(?:[0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b")
SITE_SIGN = re.compile(r"""\bid="i-([a-z-]+)"|^\s+\['([a-z-]+)', '[-\d. ]+', '<""", re.MULTILINE)
SITE_TEXT = re.compile(r'"(?:[^"\\\n]|\\.)*"|`[^`]*`')


def check_site_demo(root: Path, awaited: set[str] = SITE_AWAITED) -> list[str]:
    site = root / SITE
    spec = tomllib.loads((root / LOOK_SPEC).read_text(encoding="utf-8"))
    files = {p.name: p.read_text(encoding="utf-8") for p in sorted(site.glob("*")) if p.suffix in (".js", ".css", ".html")}
    problems = []

    def found(name: str, at: int, why: str) -> None:
        problems.append(f"site-demo: {SITE}/{name}:{files[name].count(chr(10), 0, at) + 1}: {why}")

    table = SITE_WORDS.search(files.get("demo-words.js", ""))
    if not table:
        return [f"site-demo: {SITE}/demo-words.js has no `Demo.words`: this rule has to follow it"]
    for key, said in json.loads(table.group(1)).items():
        at = files["demo-words.js"].index(f'"{key}"')
        real = spec["copy"].get(key)
        if real is None and key in awaited:
            continue
        if real is None:
            found("demo-words.js", at, f"`{key}` is not in `[copy]` of {LOOK_SPEC}: the app no longer says it")
        elif key == "menu_rows":
            for row in sorted(set(said) - set(real)):
                found("demo-words.js", at, f"no menu of the app says {row!r} (`copy.menu_rows` in {LOOK_SPEC})")
        elif said != real:
            found("demo-words.js", at, f"`{key}` says {said!r}, the app {real!r}")

    colours = {**spec["colors"], **{state: v["color"] for state, v in spec["status"].items() if isinstance(v, dict)}, **spec["swatches"]}
    known = {v.lower() for v in [*colours.values(), *spec["colors"]["ansi"].values(), *spec["colors"]["code"].values()]
             if isinstance(v, str) and v.startswith("#")}
    whole = lambda hex_: "#" + "".join(c * 2 for c in hex_[1:]) if len(hex_) == 4 else hex_.lower()
    lengths = {f"{t}-{k}".replace("_", "-"): v for t, keys in spec["metrics"].items() if isinstance(keys, dict)
               for k, v in keys.items()} | {k.replace("_", "-"): v for k, v in spec["metrics"].items()}
    for name in (n for n in files if n.endswith(".css")):
        text = files[name]
        for m in SITE_COLOUR.finditer(text):
            real = colours.get(m.group(1).replace("-", "_"))
            if real is None and m.group(1) in awaited:
                continue
            if real != whole(m.group(2)):
                found(name, m.start(), f"--{m.group(1)} is {m.group(2)}, in {LOOK_SPEC} {real or 'there is none'}")
        for m in SITE_LENGTH.finditer(text):
            real = lengths.get(m.group(1))
            if not name.startswith("demo") or real is None and m.group(1) in awaited:
                continue
            if real != int(m.group(2)):
                found(name, m.start(), f"--{m.group(1)} is {m.group(2)}px, in {LOOK_SPEC} {real or 'there is none'}")
        for m in SITE_HEX.finditer(text):
            line = text.count("\n", 0, m.start())
            if whole(m.group()) not in known and "site-demo:" not in text.splitlines()[line]:
                found(name, m.start(), f"{m.group()} is no colour of the app")

    icons = spec["icons"]
    problems += [f"site-demo: the spec has `{name}` now: take it out of SITE_AWAITED" for name in sorted(awaited)
                 if name in spec["copy"] or name in colours or name in lengths or name in icons]
    signs = {*icons, *spec["signs"]["drawn"], *(g["name"] for g in icons["curated"])}
    # The names the page has for two of them, and the mark of GitHub's button, which is not in the window.
    signs |= {"files", "github"}
    for name, text in files.items():
        for m in SITE_SIGN.finditer(text):
            sign = m.group(1) or m.group(2)
            if sign.replace("-", "_") not in signs | awaited:
                found(name, m.start(), f"the app has no sign `{sign}` (`[signs]` and `[icons]` in {LOOK_SPEC})")
    words = [(re.compile(pattern), say) for pattern, say in spec["words"]["avoid"]]
    for name in (n for n in files if n.startswith("demo") and n.endswith(".js") and n not in ("demo-icons.js", "demo-glyphs.js")):
        # What the invented agents print is theirs; only what the window and the guide say is ours.
        if name == "demo-data.js":
            continue
        for m in SITE_TEXT.finditer(files[name]):
            text = m.group()[1:-1]
            if " " not in text and not text[:1].isupper():
                continue
            line = files[name].count("\n", 0, m.start())
            for pattern, say in words:
                if (hit := pattern.search(text)) and "site-demo:" not in files[name].splitlines()[line]:
                    found(name, m.start(), f"{hit.group()!r} in {text[:60]!r}: {say}")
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

        for file, text in [
            (ACTIONS, 'pub const OPEN: &str = "a.open";\npub const ACTIONS: &[ActionDef] = &[\n    def(OPEN, "x", Ctx::Global),\n'
                      '    def(\n        "a.new",\n        "y",\n    ),\n    def("a.lost", "z", Ctx::Global),\n'
                      '    def(crate::vm::a::FAR, "f", Ctx::Global),\n];\n'),
            ("crates/zookeepr-app/src/vm/a.rs", 'pub const FAR: &str = "a.far";\n'),
            (GUIDE, "    zookeepr thing new X\n"),
        ]:
            (root / file).parent.mkdir(parents=True, exist_ok=True)
            (root / file).write_text(text)
        (root / AGENT_COMMANDS).write_text("# c\na.open - the window's\na.new = thing new\na.lost - gap\na.far - gap\n")
        if got := check_agent_commands(root):
            failures.append(f"a complete list of commands reported {got}")
        (root / AGENT_COMMANDS).write_text("a.open -\na.new = thing old\na.gone - x\n")
        got = check_agent_commands(root)
        want = ["write `<action>", "names no `zookeepr thing old`", "`a.gone` is no action", "cannot do `a.open`",
                "cannot do `a.lost`", "cannot do `a.far`"]
        if len(got) != len(want) or not all(any(w in g for g in got) for w in want):
            failures.append(f"agent-commands: got {got}")

        areas = root / "ci/test-areas.txt"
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
        # A name that resolves to no target, in an area and in a suite.
        areas.write_text("core cli_* lonely gone\nINT-09 old_*\n")
        got = check_test_areas(root, meta)
        want = ["`gone` matches no test target", "`old_*` matches no test target"]
        if len(got) != len(want) or not all(w in p for w, p in zip(want, got)):
            failures.append(f"unresolved names: got {got}")
        table = root / HARNESS_TABLE
        table.with_suffix("").mkdir(parents=True)
        table.write_text("table! {\n    Claude = claude::SPEC,\n    Omp = omp::SPEC,\n}\n")
        (table.with_suffix("") / "claude.rs").write_text(
            '    key: "claude",\n    name: "Claude Code",\n    app_ids: &["claude-code"],\n    retired: false,\n')
        (table.with_suffix("") / "omp.rs").write_text(
            '    key: "omp",\n    name: "omp",\n    app_ids: &["omp", "oh-my-pi"],\n    retired: false,\n')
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
            'const K: (&str, Icon) = ("tab.new_omp", Icon::Shell);\n'
            'const L: &str = "Claude Code, omp";\n'
            'const M: Icon = Icon::Claude;\n'
            'const N: &str = "Claude Code sets the tab.new_ tone";\n'
        )
        (root / "crates/zookeepr/src/ipc/seeded_tests.rs").write_text("fn t() { let h = Harness::Claude; }\n")
        (root / "crates/zookeepr/src/agent/launch.rs").write_text("fn f() { let h = Harness::Claude; }\n")
        app = root / "crates/zookeepr-app/src/vm"
        (app / "tabs").mkdir(parents=True)
        icons = root / APP_ICONS
        icons.mkdir(parents=True)
        (icons / "claude.svg").write_text("<svg/>")
        (icons / "omp.svg").write_text("<svg/>")
        claude = '    Claude = "claude", "Claude Code", skill Claude, keys ["Ctrl+Shift+2"];\n'
        omp = '    Omp = "omp", "omp", skill Agents, keys [];\n'
        (app / "tabs/harness.rs").write_text(claude + omp + "fn t() { let h = Harness::Omp; }\n")
        (app / "jump.rs").write_text("fn t() { let h = Harness::Omp; }\n")
        got = check_harness_names(root, test_sources(root))
        where = sorted(re.search(r"(\S+:\d+):", p).group(1) for p in got)
        want = ["crates/zookeepr-app/src/vm/jump.rs:1", "crates/zookeepr/src/agent/launch.rs:1"]
        want += [f"crates/zookeepr/src/ipc/seeded.rs:{n}" for n in (1, 16, 17, 18, 19, 2, 3, 4, 5, 6)]
        if where != want:
            failures.append(f"harness-names flagged {where}, expected {want}")
        for rows, says in [
            (omp + claude, "not in the order"),
            (claude.replace("Claude Code", "Claude"), "no harness the core supports by that name"),
            (claude + omp.replace('"omp", "omp"', '"later", "Later"'), "no harness the core supports by that name"),
            ("", "no row found"),
        ]:
            (app / "tabs/harness.rs").write_text(rows)
            if not any(says in problem for problem in check_app_harnesses(root)):
                failures.append(f"harness-names took the app rows {rows!r}")
        (app / "tabs/harness.rs").write_text(claude)
        if got := check_app_harnesses(root):
            failures.append(f"harness-names refused a harness without a row in the app: {got}")
        (icons / "claude.svg").unlink()
        spec = table.with_suffix("") / "claude.rs"
        spec.write_text(spec.read_text().replace("retired: false", "retired: true"))
        got = check_app_harnesses(root)
        if len(got) != 2 or "take the row out" not in got[0] or "has no mark" not in got[1]:
            failures.append(f"harness-names with a retired harness in the app and no mark: got {got}")
        table.write_text("pub enum Harness {}\n")
        got = check_harness_names(root, test_sources(root))
        if len(got) != 1 or "no harness found" not in got[0]:
            failures.append(f"harness-names with an unreadable table: got {got}")

        skips = root / "crates/s/tests/skips.rs"
        skips.parent.mkdir(parents=True)
        skips.write_text(
            '#[test]\nfn silent() {\n    let Some(x) = tool() else { return };\n}\n'
            '#[test]\n#[cfg(unix)]\nfn statement() {\n    if is_root() {\n        return;\n    }\n}\n'
            '#[test]\nfn in_closure() {\n    case(|| match tool() { None => return, Some(_) => {} });\n}\n'
            'zk_journey! {\n    fn j(j) {\n        if absent() { return }\n    }\n}\n'
            'fn printed() {\n    eprintln!("skipped: no dbus-daemon");\n}\n'
            '#[test]\nfn helper_skip() {\n    return zookeepr_testkit::skip_without("dbus", "none");\n}\n'
            '#[test]\nfn child() {\n    // not-a-skip: the child half\n    let Ok(_) = var() else { return };\n'
            '    println!("{n} tests skipped_count");\n    let s = "return;"; // return;\n}\n'
            'fn not_a_test() {\n    return;\n}\n'
        )
        inline = root / "crates/s/src/lib.rs"
        inline.parent.mkdir(parents=True)
        inline.write_text("fn product() { return; }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n"
                          "        return;\n    }\n}\n")
        got = check_silent_skip(root, [skips, inline])
        where = [re.search(r"(\S+:\d+):", p).group(1) for p in got]
        want = [f"crates/s/tests/skips.rs:{n}" for n in (3, 9, 14, 18, 22)] + ["crates/s/src/lib.rs:6"]
        if where != want:
            failures.append(f"silent-skip flagged {where}, expected {want}")

        defaulted = root / "crates/s/tests/defaulted.rs"
        defaulted.write_text(
            'fn a(list: Value) {\n    let rows = list["rows"].as_array().cloned().unwrap_or_default();\n'
            '    assert!(rows.iter().all(|r| r.is_null()));\n}\n'
            'fn b() {\n    let runs = fs::read_to_string(&p).unwrap_or_default();\n'
            '    assert!(!runs.contains("claude"));\n}\n'
            'fn c(n: Value) {\n    assert!(!n.as_str().unwrap_or_default().contains("x"));\n}\n'
            'fn d(n: Option<Vec<u8>>) {\n    assert!(n.unwrap_or_default().iter().all(|b| *b == 0));\n}\n'
            'fn ok(n: Value) {\n    let text = n.as_str().unwrap_or_default();\n    assert!(text.contains("x"));\n'
            '    let kept = n.as_str().expect("set");\n    assert!(!kept.contains("y"));\n}\n'
            'fn other_scope(text: &str) {\n    assert!(!text.contains("y"));\n}\n'
            'fn exempted(x: Option<String>) {\n    let allowed = x.unwrap_or_default();\n'
            '    // defaulted: an empty set is the strict side\n    assert!(!allowed.contains("y"));\n}\n'
        )
        got = check_defaulted_assert(root, [defaulted])
        where = [re.search(r"(\S+:\d+):", p).group(1) for p in got]
        want = [f"crates/s/tests/defaulted.rs:{n}" for n in (3, 7, 10, 13)]
        if where != want:
            failures.append(f"defaulted-assert flagged {where}, expected {want}")

        app = root / LOOK_APP
        (app / "ui/root").mkdir(parents=True)
        (root / "docs/ui").mkdir(parents=True)
        (root / LOOK_SPEC).write_text("[words]\navoid = [['\\bblocked\\b', \"say that it waits for you\"]]\n[signs]\ndrawn = [\"check\"]\n")
        (app / "icons.rs").write_text('icons! {\n    Check = "check";\n    Play = "play";\n}\n')
        (app / "ui/theme.rs").write_text("const BG: Color = Color::hex(0x000000);\nlet a = BLOCKED.color;\n")
        (app / "ui/root/bar.rs").write_text("icon(Icon::Disconnected);\n")
        (app / "ui/page.rs").write_text(
            'let a = Color::hex(0xffffff);\n'
            'let b = theme::BLOCKED.color;\n'
            'let c = icon(Icon::Disconnected);\n'
            'let d = div()\n    .role(Role::Button)\n    .hairline_frame(line, window);\n'
            'let e = "The agent is blocked";\n'
            'let f = "blocked"; // "a blocked one"\n'
            '// one-look: what ssh itself calls it\nlet g = "A blocked port";\n'
            'let h = div().role(Role::Button);\nlet i = div().hairline_frame(line, window);\n'
            'fn sign() {}\nlet j = div().rounded_full();\n'
            '#[cfg(test)]\nmod tests {\n    const J: &str = "a blocked one";\n}\n')
        found = check_one_look(root)
        where = sorted(int(at.group(1)) for p in found if (at := re.search(r"page\.rs:(\d+):", p)))
        if where != [1, 2, 3, 5, 7, 14] or len(found) != 7 or "`play` is new" not in found[0]:
            failures.append(f"one-look found {found}, expected the sign `play` and lines 1, 2, 3, 5, 7 and 14 of page.rs")
        (root / LOOK_SPEC).write_text("")
        if not check_one_look(root):
            failures.append("one-look passed without its word list")

        door = root / DOOR
        door.mkdir(parents=True, exist_ok=True)
        (door / "keyboard.rs").write_text("fn f() { window.focus(&h, cx); }\n")
        (door / "tabs.rs").write_text(
            "fn f() {\n    window.focus(&h, cx);\n    s.mirrors\n        .focus(id, window, cx);\n"
            "    self.front.by_hand = true;\n    this.update_in(cx, |this, _, _| ());\n    this.by_itself(cx, |_, _| ());\n"
            "    // his-hand: he pressed it\n    root.update(cx, |_, _| ());\n    self.as_his(|_| ());\n    self.by_hand(cx);\n"
            "    view.update(cx, |_, _| ());\n}\n#[cfg(test)]\nmod tests {\n    fn g() { window.focus(&h, cx); }\n}\n")
        got = [int(re.search(r"tabs\.rs:(\d+):", p).group(1)) for p in check_front_door(root)]
        if sorted(got) != [2, 3, 5, 6, 10, 11]:
            failures.append(f"front-door found lines {got}")

        (root / SITE).mkdir()
        (root / LOOK_SPEC).write_text(
            '[words]\navoid = [["\\\\bblocked\\\\b", "say that it waits for you"]]\n[signs]\ndrawn = ["check"]\n'
            '[icons]\ncurated = [{ name = "owl", cp = "f03d2" }]\n[copy]\nsave = "Save"\nmenu_rows = ["Pin"]\n'
            '[colors]\nbg = "#000000"\n[colors.ansi]\n[colors.code]\n[status.done]\ncolor = "#65de9a"\n[swatches]\n'
            '[metrics.rail]\nwidth = 44\n')
        (root / "site/demo-words.js").write_text('Demo.words = {\n  "save": "Keep",\n  "gone": "Gone",\n  "menu_rows": ["Pin", "Fly"]\n};\n')
        (root / "site/demo.css").write_text(
            ".frame { --rail-width: 44px; }\n.a { --rail-width: 45px; }\n.b { --bg: #000; --done: #65de9a; }\n"
            ".c { --bg: #111; }\n.d { color: #123456; } /* site-demo: the page's own */\n")
        (root / "site/demo-icons.js").write_text("  ['owl', '0 0 9 9', '<path/>'],\n  ['play', '0 0 9 9', '<path/>'],\n")
        (root / "site/demo-view.js").write_text('const a = "It waits for you";\nconst b = "It is blocked";\nconst c = "blocked";\n')
        got = sorted(re.search(r"site/(\S+:\d+):", p).group(1) for p in check_site_demo(root, set()))
        want = ["demo-icons.js:2", "demo-view.js:2", "demo-words.js:2", "demo-words.js:3", "demo-words.js:4",
                "demo.css:2", "demo.css:4", "demo.css:4"]
        if got != want:
            failures.append(f"site-demo found {got}, expected {want}")
        if not any("take it out" in p for p in check_site_demo(root, {"save"})):
            failures.append("site-demo did not say that what it waits for has come")

        core = root / whose_path.CORE
        for name in ("changes", "files", "store"):
            (core / name).mkdir(parents=True, exist_ok=True)
        (core / "files/here.rs").write_text("fn f() { std::fs::read(p); }\n")
        (core / "store/sys.rs").write_text("fn f() { std::fs::read(p); }\n")
        (core / "changes/new.rs").write_text(
            "fn f() {\n    std::fs::read(p);\n    // whose-path: git's own\n    fs::remove_file(p);\n"
            "    let at = Path::new(view.root).join(rel);\n    Path::new(p).is_dir();\n    File::open(p);\n"
            "    here.meta().is_ok_and(|meta| meta.is_file());\n    at.exists();\n    lines.join(x);\n}\n"
            "#[cfg(test)]\nmod tests {\n    fn g() { fs::write(p, x); }\n}\n")
        found = whose_path.check(root, test_sources(root), globals())
        got = [m.group(1) for p in found if (m := re.search(r"src/(\S+:\d+):", p))]
        if got != [f"changes/new.rs:{line}" for line in (2, 5, 6, 7, 9)]:
            failures.append(f"whose-path found {got}")
        if any("store/sys.rs" in p for p in found) or not any("log.rs looks at nothing" in p for p in found):
            failures.append("whose-path does not hold its own table to the sources")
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
    problems += check_affected_targets(ROOT, metadata)
    problems += check_agent_commands(ROOT)
    problems += check_harness_names(ROOT, test_sources(ROOT))
    problems += check_silent_skip(ROOT, test_sources(ROOT))
    problems += check_defaulted_assert(ROOT, test_sources(ROOT))
    problems += whose_path.check(ROOT, test_sources(ROOT), globals())
    problems += check_one_look(ROOT)
    problems += check_site_demo(ROOT)
    problems += check_front_door(ROOT)
    for p in problems:
        print(f"test-policy: {p}", file=sys.stderr)
    if problems:
        print(f"test-policy: {len(problems)} problem(s)", file=sys.stderr)
        return 1
    print("test-policy: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
