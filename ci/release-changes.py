#!/usr/bin/env python3
"""The changelog, one small file per change (changes/README.md, AC-BUILD-30).

  python3 ci/release-changes.py check [--base REF]    every changes/*.md is one valid line; with REF, product code that
                                                      differs from REF comes with one
  python3 ci/release-changes.py collect VERSION DATE  put the lines into CHANGELOG.md as VERSION's section, delete the files
  python3 ci/release-changes.py section VERSION       print VERSION's section, for ci/release-notes.sh
  python3 ci/release-changes.py --selftest

A section starts with `### In short`: one to six bullets in plain words, written by hand after `collect`. Until then
`section` fails, so no release goes out without it.
"""
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
KINDS = ("New", "Changed", "Fixed")
# A change nobody notices: the line says why, and `collect` drops it.
INTERNAL = "Internal"
MAX_CHARS = 160
MAX_SHORT = 6
UNRELEASED = "## [Unreleased]\n"
LINE = re.compile(rf"({'|'.join((*KINDS, INTERNAL))}): \S.*")
PRODUCT = re.compile(r"crates/(?!zookeepr-testkit/)[^/]+/(src|build\.rs)|dist/(?!tests/)")


def entries(root: Path) -> list[Path]:
    return sorted(p for p in (root / "changes").glob("*") if p.name != "README.md")


def line_problem(name: str, text: str) -> str | None:
    """Why the file `name` holding `text` is no valid change, or None."""
    line = text.removesuffix("\n")
    if not re.fullmatch(r"[a-z0-9-]+\.md", name):
        return "the name must be lowercase words joined by `-`, ending in .md"
    if "\n" in line or not LINE.fullmatch(line):
        return f"must be one line starting with {', '.join(k + ':' for k in (*KINDS, INTERNAL))}"
    if len(line) > MAX_CHARS:
        return f"{len(line)} characters, at most {MAX_CHARS}: say it shorter"
    return None


def missing_entry(changed: list[str]) -> bool:
    """Whether the changed paths touch the product without a change line (or the release that collects them)."""
    told = any(p == "CHANGELOG.md" or (p.startswith("changes/") and p != "changes/README.md") for p in changed)
    return not told and any(PRODUCT.match(p) for p in changed)


def collected(changelog: str, lines: list[str], version: str, date: str) -> str:
    """`changelog` with the section of `version` made of `lines`."""
    if f"## [{version}]" in changelog or changelog.count(UNRELEASED) != 1:
        raise ValueError(f"CHANGELOG.md has a [{version}] section already, or not exactly one [Unreleased]")
    out = f"## [{version}] - {date}\n\n### In short\n"
    for kind in KINDS:
        texts = [line.removeprefix(f"{kind}: ") for line in lines if line.startswith(f"{kind}: ")]
        if texts:
            out += f"\n### {kind}\n\n" + "".join(f"- {text}\n" for text in texts)
    head, tail = changelog.split(UNRELEASED)
    return f"{head}{UNRELEASED}\n{out}\n{tail.lstrip(chr(10))}"


def section(changelog: str, version: str) -> str:
    """The body of `version`'s section, which must start with a short summary."""
    found = re.search(rf"^## \[{re.escape(version)}\][^\n]*\n(.*?)(?=^## |\Z)", changelog, re.S | re.M)
    if not found or not found[1].strip():
        raise ValueError(f"CHANGELOG.md has no `## [{version}]` section (or it is empty): cut the release section first")
    body = found[1].strip()
    short = re.match(r"### In short\n(.*?)(?=^### |\Z)", body, re.S | re.M)
    bullets = len(re.findall(r"^- ", short[1], re.M)) if short else 0
    if not 1 <= bullets <= MAX_SHORT:
        raise ValueError(f"[{version}] must start with `### In short` and 1 to {MAX_SHORT} bullets, it has {bullets}")
    return body + "\n"


def check(root: Path, base: str | None) -> list[str]:
    problems = [f"changes/{p.name}: {why}" for p in entries(root) if (why := line_problem(p.name, p.read_text()))]
    if base:
        diff = subprocess.run(["git", "diff", "--name-only", f"{base}...HEAD"], cwd=root, check=True,
                              capture_output=True, text=True).stdout.splitlines()
        if missing_entry(diff):
            problems.append("product code changed without a line in changes/ (changes/README.md); when no user can notice "
                            f"it, say why: `{INTERNAL}: …`")
    return problems


def collect(root: Path, version: str, date: str) -> None:
    files = entries(root)
    changelog = root / "CHANGELOG.md"
    changelog.write_text(collected(changelog.read_text(), [p.read_text().strip() for p in files], version, date))
    for path in files:
        path.unlink()


def selftest() -> int:
    failures = []

    def expect(what: str, got, want) -> None:
        if got != want:
            failures.append(f"{what}: got {got!r}, want {want!r}")

    def fails(what: str, call) -> None:
        try:
            call()
        except ValueError:
            return
        failures.append(f"{what}: did not fail")

    for name, text, ok in [
        ("tab-tip.md", "New: Hovering a tab shows its full name.\n", True),
        ("x.md", "Internal: a refactoring.\n", True),
        ("x.md", "New: " + "a" * (MAX_CHARS - 5), True),
        ("x.md", "New: " + "a" * (MAX_CHARS - 4), False),
        ("x.md", "Added: a thing\n", False),
        ("x.md", "New: \n", False),
        ("x.md", "New: one\nNew: two\n", False),
        ("Tab Tip.md", "New: a\n", False),
        ("x.txt", "New: a\n", False),
    ]:
        expect(f"line {name} {text[:20]!r}", line_problem(name, text) is None, ok)
    for paths, want in [
        (["crates/zookeepr/src/main.rs"], True),
        (["dist/install.ps1", "changes/README.md"], True),
        (["crates/zookeepr/src/main.rs", "changes/x.md"], False),
        (["crates/zookeepr/src/main.rs", "CHANGELOG.md"], False),
        (["crates/zookeepr/tests/a.rs", "crates/zookeepr-testkit/src/a.rs", "dist/tests/a.sh", "docs/PLAN.md"], False),
    ]:
        expect(f"missing entry for {paths}", missing_entry(paths), want)

    old = "# Changelog\n\n## [Unreleased]\n\n## [0.1.0] - 2026-01-01\n\nOld.\n"
    new = collected(old, ["Fixed: b", "Internal: c", "New: a", "New: d"], "0.2.0", "2026-02-02")
    expect("collected", new, "# Changelog\n\n## [Unreleased]\n\n## [0.2.0] - 2026-02-02\n\n### In short\n\n### New\n\n"
           "- a\n- d\n\n### Fixed\n\n- b\n\n## [0.1.0] - 2026-01-01\n\nOld.\n")
    fails("a second section", lambda: collected(new, [], "0.2.0", "d"))
    fails("a section without its summary", lambda: section(new, "0.2.0"))
    fails("a section without In short", lambda: section(old, "0.1.0"))
    fails("an unknown version", lambda: section(old, "0.3.0"))
    short = new.replace("### In short\n", "### In short\n\n- One.\n")
    expect("section", section(short, "0.2.0"), "### In short\n\n- One.\n\n### New\n\n- a\n- d\n\n### Fixed\n\n- b\n")
    fails("a summary that is too long", lambda: section(short.replace("- One.\n", "- One.\n" * (MAX_SHORT + 1)), "0.2.0"))

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "changes").mkdir()
        (root / "changes/README.md").write_text("kept")
        (root / "changes/a.md").write_text("New: a\n")
        (root / "CHANGELOG.md").write_text(old)
        expect("a valid directory", check(root, None), [])
        collect(root, "0.2.0", "2026-02-02")
        expect("files after collect", [p.name for p in (root / "changes").iterdir()], ["README.md"])
        expect("changelog after collect", "- a\n" in (root / "CHANGELOG.md").read_text(), True)

    for failure in failures:
        print(f"release-changes selftest: {failure}", file=sys.stderr)
    print(f"release-changes selftest: {'FAILED' if failures else 'ok'}")
    return 1 if failures else 0


def main(args: list[str]) -> int:
    try:
        match args:
            case ["--selftest"]:
                return selftest()
            case ["check"] | ["check", "--base", _]:
                problems = check(ROOT, args[2] if len(args) == 3 else None)
                for problem in problems:
                    print(f"release-changes: {problem}", file=sys.stderr)
                if not problems:
                    print(f"release-changes: ok ({len(entries(ROOT))} for the next release)")
                return 1 if problems else 0
            case ["collect", version, date]:
                collect(ROOT, version, date)
                return 0
            case ["section", version]:
                print(section((ROOT / "CHANGELOG.md").read_text(), version), end="")
                return 0
    except ValueError as err:
        print(f"release-changes: {err}", file=sys.stderr)
        return 1
    print(__doc__, file=sys.stderr)
    return 64


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
