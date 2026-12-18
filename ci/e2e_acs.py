"""Which acceptance criteria each int and e2e test cites (shared by ci/e2e-report.py and ci/quarantine.py; M2.B1).

A test's ACs are the `AC-<AREA>-<n>` ids in its doc comment and attributes, in its body (journey steps cite theirs with
`j.step(…, &["AC-…"], …)`) and in the `//!` header of its file. Tests are keyed `<binary>::<fn name>`, where the binary
is the stem of the root file under `crates/*/tests/` and the modules it pulls in (`#[path = …]`, `<stem>/`).
Journeys (`zk_journey! { id = "E2E-nn", …, tier = "…", fn e2e_nn_…(j) {…} }`) also record their id and tier.
"""
import re
from pathlib import Path

AC = re.compile(r"\bAC-[A-Z]+-\d+[a-z]?\b")
FN = re.compile(r"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?fn\s+([a-z_][a-z0-9_]*)\s*[(<]", re.M)
JOURNEY = re.compile(
    r'zk_journey!\s*\{\s*id\s*=\s*"(E2E-\d\d)"\s*,\s*milestone\s*=\s*"[^"]*"\s*,\s*platforms\s*=\s*"([^"]*)"\s*,'
    r'\s*tier\s*=\s*"(\w+)"\s*,\s*fn\s+(\w+)\s*\(',
)
PATH_ATTR = re.compile(r'#\[path\s*=\s*"([^"]+)"\]')
TEST_ATTR = re.compile(r"#\[(?:test|rstest|zk_journey)\b")


def block_end(text: str, start: int) -> int:
    """Index just past the `{…}` block that opens at or after `start` (braces counted naively)."""
    i = text.find("{", start)
    if i < 0:
        return len(text)
    depth = 0
    for j in range(i, len(text)):
        c = text[j]
        if c == "{":
            depth += 1
        elif c == "}":
            depth -= 1
            if depth == 0:
                return j + 1
    return len(text)


def leading_block(text: str, pos: int) -> str:
    """The doc-comment and attribute lines directly above `pos`."""
    lines = text[:pos].splitlines()
    out = []
    for line in reversed(lines):
        s = line.strip()
        if s.startswith("///") or s.startswith("#[") or s.startswith("//"):
            out.append(s)
        else:
            break
    return "\n".join(reversed(out))


def header(text: str) -> set:
    acs = set()
    for line in text.splitlines():
        s = line.strip()
        if s.startswith("//!"):
            acs.update(AC.findall(s))
        elif s and not s.startswith("#!["):
            break
    return acs


def scan_file(text: str) -> tuple[dict, dict]:
    """({fn name: ACs} of the tests, {fn name: (E2E id, tier, platforms)} of the journeys) of one source file."""
    tests, journeys = {}, {}
    head = header(text)
    for m in JOURNEY.finditer(text):
        name = m.group(4)
        body = text[m.end(): block_end(text, m.end())]
        tests[name] = head | set(AC.findall(body)) | set(AC.findall(leading_block(text, m.start())))
        journeys[name] = (m.group(1), m.group(3), m.group(2))
    for m in FN.finditer(text):
        name = m.group(1)
        lead = leading_block(text, m.start())
        if name in tests or not TEST_ATTR.search(lead):
            continue
        body = text[m.end(): block_end(text, m.end())]
        tests[name] = head | set(AC.findall(lead)) | set(AC.findall(body))
    return tests, journeys


def binary_files(root_file: Path) -> list[Path]:
    files = [root_file]
    sub = root_file.with_suffix("") if root_file.name != "main.rs" else root_file.parent
    if sub.is_dir():
        files += sorted(p for p in sub.rglob("*.rs") if p != root_file)
    for rel in PATH_ATTR.findall(root_file.read_text(errors="replace")):
        p = (root_file.parent / rel).resolve()
        if p.is_file() and p not in files:
            files.append(p)
    return files


def scan(root: Path) -> tuple[dict, dict]:
    """({"<binary>::<fn>": ACs}, {"<binary>::<fn>": (E2E id, tier, platforms)}) of the int and e2e tests."""
    tests, journeys = {}, {}
    for tdir in sorted(root.glob("crates/*/tests")):
        roots = [(p.stem, p) for p in sorted(tdir.glob("*.rs"))]
        roots += [(d.name, d / "main.rs") for d in sorted(tdir.iterdir()) if (d / "main.rs").is_file()]
        for binary, rf in roots:
            if binary.startswith("fast_") or binary == "ui":
                continue  # the unit tier and the UI pixel suite, not int or e2e
            for f in binary_files(rf):
                t, j = scan_file(f.read_text(errors="replace"))
                for name, acs in t.items():
                    tests.setdefault(f"{binary}::{name}", set()).update(acs)
                for name, meta in j.items():
                    journeys[f"{binary}::{name}"] = meta
    return tests, journeys


def key_of(binary: str, test: str) -> str:
    """The scan key of a nextest test (`<binary>`, `<module path>::<fn>`)."""
    return f"{binary}::{test.rsplit('::', 1)[-1]}"
