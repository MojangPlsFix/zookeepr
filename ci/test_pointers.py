"""The `pointers` rule of ci/e2e-coverage.py: every `Test:` pointer of an acceptance criterion names something real.

A pointer is a backticked token of the Test bullet or column that looks like a file, or continues one:
  `path/to/file.rs::tests::name`   the file exists and has `fn name` (also in its `mod x;` / `#[path]` modules)
  `…/dir/file.rs::name`            as above, for a file that ends in `dir/file.rs`; a bare `file.rs` likewise
  `dir/*.toml`, `name_*_rest`      a glob of files, a family of functions; `file.rs::tests` is the test module
  `::name`, `…::name`, `name`      another function (or CI step) of the pointer before it; `{a, b}` names several
  `….yml::job/step`                the workflow has that job, with a step of that `name` or `id`
  `justfile::recipe`, `just x`     the justfile has that recipe
  `file.sh::name`, `file.ps1::name` the script names it
  `file.md#anchor`, `file.md::anchor`, `file.md §Title`   the document has that heading
Other backticked words (rule names, variables, flags) are not pointers. ci/test-pointer-allow.txt lists the criteria
no test fully proves, and only shrinks:
  `AC-ID pointer  # why`   nothing proves the statement, and its Test still names something that does not exist; an
                           entry whose pointer resolves, or is gone from its criterion, is a violation
  `AC-ID partial  # gap`   Test names what proves part of it and says `(partly`; the two go together
"""
import re
from pathlib import Path

from coverage_common import withdrawn

ALLOW = "ci/test-pointer-allow.txt"
PARTLY = "partial"
ROOTS = ("crates", ".github", "ci", "dist", "docs", "scripts")
TOKEN = re.compile(r"`([^`]+)`(?:\s*§\s*([^;,`(|]+))?")
FILE = re.compile(r"(\.(rs|sh|ps1|py|yml|toml|md|json)$)|^justfile$")
NAME = re.compile(r"[a-z][a-z0-9]*(?:_[a-z0-9]+)+|\{[^}]*\}")
MODULE = re.compile(r'(?:#\[path\s*=\s*"([^"]+)"\]\s*)?^[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;', re.M)


class Tree:
    """The files pointers may name, read once."""

    def __init__(self, root: Path):
        self.root = root
        self.files = [p.relative_to(root).as_posix() for d in ROOTS for p in (root / d).rglob("*") if p.is_file()]
        self.texts: dict[str, str] = {}

    def read(self, rel: str) -> str:
        if rel not in self.texts:
            self.texts[rel] = (self.root / rel).read_text(encoding="utf-8", errors="replace")
        return self.texts[rel]

    def find(self, path: str) -> list[str]:
        if "*" in path:
            return [p.relative_to(self.root).as_posix() for p in self.root.glob(path)]
        if (self.root / path).is_file():
            return [path]
        short = path.removeprefix("…/")
        if short == path and "/" in path:
            return []
        return [f for f in self.files if f == short or f.endswith("/" + short)]

    def rust_has(self, rel: str, name: str, seen: set) -> bool:
        if rel in seen or not (self.root / rel).is_file():
            return False
        seen.add(rel)
        text = self.read(rel)
        word = re.escape(name).replace(r"\*", r"\w*")
        kind = "mod" if name == "tests" else "fn"
        if re.search(rf"\b{kind}\s+{word}\b", text):
            return True
        here = Path(rel)
        own = here.parent if here.stem in ("mod", "lib", "main") else here.parent / here.stem
        for path, mod in MODULE.findall(text):
            children = [here.parent / path] if path else [own / f"{mod}.rs", own / mod / "mod.rs", here.parent / f"{mod}.rs"]
            if any(self.rust_has(c.as_posix(), name, seen) for c in children):
                return True
        return False


def slug(heading: str) -> str:
    return re.sub(r"[^\w\- ]", "", heading.strip().lower()).replace(" ", "-")


def has(tree: Tree, rel: str, name: str) -> bool:
    """Whether file `rel` has `name`, read by the kind of file it is."""
    if rel.endswith(".rs"):
        return tree.rust_has(rel, name.rsplit("::", 1)[-1], set())
    text = tree.read(rel)
    if rel == "justfile":
        return re.search(rf"^@?{re.escape(name)}(\s[^\n=]*)?:(?!=)", text, re.M) is not None
    if rel.endswith(".yml"):
        job, _, step = name.partition("/")
        block = re.search(rf"^  {re.escape(job)}:\n((?:(?:   .*)?\n)*)", text + "\n", re.M)
        if not block:
            return False
        return not step or re.search(rf"^\s*(?:- )?(?:name|id): [\"']?{re.escape(step)}[\"']?\s*(?:#.*)?$", block[1], re.M) is not None
    if rel.endswith(".md"):
        headings = re.findall(r"^#{1,6} (.*)$", text, re.M)
        return any(slug(h) == name for h in headings) or f'id="{name}"' in text
    return re.search(rf"(?<![\w-]){re.escape(name)}(?![\w-])", text) is not None


def pointers(field: str):
    """(pointer as written, file or None for a continuation, names, section) of a Test field."""
    last = None
    for token, section in TOKEN.findall(field):
        token, inner = (token.split(" §", 1) + [""])[:2]
        section = (inner or section).strip().rstrip(".")
        written = token + (f" §{section}" if section else "")
        if token.startswith("just "):
            yield written, "justfile", [token.split()[1]], ""
            continue
        if token.startswith(("::", "…::")):
            yield written, last, [token.split("::", 1)[1]], section
            continue
        if NAME.fullmatch(token):
            names = [n.strip() for n in token.strip("{}").split(",") if n.strip()]
            yield written, last, names, section
            continue
        path, *anchor = token.split("#", 1)
        path, _, name = path.partition("::")
        if path.startswith("/") or not FILE.search(path):
            continue
        last = path
        names = [n.strip() for n in name.strip("{}").split(",") if n.strip()] if name else []
        yield written, path, names + anchor, section


def broken(tree: Tree, path: str | None, names: list[str], section: str) -> str | None:
    """Why the pointer does not resolve, or None."""
    if path is None:
        return "continues no file pointer"
    found = tree.find(path)
    if not found:
        return f"no file {path}"
    for name in names:
        if not any(has(tree, f, name) for f in found):
            return f"{path} has no `{name}`"
    if section and not any(section.lower() in h.lower() for f in found for h in re.findall(r"^#{1,6} (.*)$", tree.read(f), re.M)):
        return f"{path} has no heading `{section}`"
    return None


def check(root: Path, criteria: dict[str, dict]) -> tuple[list[str], int, int]:
    """(problems, criteria nothing proves, criteria partly proven)."""
    allow_path = root / ALLOW
    allowed: set[tuple[str, str]] = set()
    problems = []
    if allow_path.exists():
        for n, line in enumerate(allow_path.read_text(encoding="utf-8").splitlines(), 1):
            entry = line.split("  #", 1)[0].strip()
            if not entry or entry.startswith("#"):
                continue
            key = tuple(entry.split(maxsplit=1))
            if len(key) != 2 or key in allowed:
                problems.append(f"pointers: {ALLOW}:{n}: want one `AC-ID pointer` per criterion and pointer")
            else:
                allowed.add(key)
    tree = Tree(root)
    partly = {ac for ac, written in allowed if written == PARTLY}
    allowed -= {(ac, PARTLY) for ac in partly}
    marked = {ac for ac, c in criteria.items() if not withdrawn(c) and "(partly" in c.get("test", "")}
    problems += [f"pointers: {ac}: Test says `(partly`, so list `{ac} partial` and the gap in {ALLOW}" for ac in sorted(marked - partly)]
    problems += [f"pointers: {ALLOW}: `{ac} partial`, but its Test does not say `(partly`; remove it" for ac in sorted(partly - marked)]
    used = set()
    for ac, c in sorted(criteria.items()):
        if withdrawn(c):
            continue
        for written, path, names, section in pointers(c.get("test", "")):
            why = broken(tree, path, names, section)
            if why is None:
                continue
            if (ac, written) in allowed:
                used.add((ac, written))
            else:
                problems.append(f"pointers: {ac}: `{written}`: {why}; point Test at what proves the statement, or list "
                                f"`{ac} {written}` in {ALLOW} if nothing does")
    for ac, written in sorted(allowed - used):
        problems.append(f"pointers: {ALLOW}: `{ac} {written}` resolves now or is no longer that criterion's; remove it")
    return problems, len({ac for ac, _ in used}), len(partly & marked)
