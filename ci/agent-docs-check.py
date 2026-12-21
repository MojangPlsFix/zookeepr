#!/usr/bin/env python3
"""AGENTS.md stays short and the project skills stay loadable and true (docs/RULES.md `agent-docs`, `just agent-docs`).

  python3 ci/agent-docs-check.py             check this checkout
  python3 ci/agent-docs-check.py --selftest  prove that each rule fails on a seeded violation

AGENTS.md loads in every agent session, so it has a line budget; procedures are skills in .agents/skills (read by omp and
Codex), each linked from .claude/skills (Claude Code) and listed in AGENTS.md. Recipes and paths they name must exist.
"""
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
AGENTS_MAX_LINES = 120
SKILL_MAX_LINES = 200  # The specification allows 500; long reference material goes in a file beside SKILL.md.
DESCRIPTION_MAX = 1024  # agentskills.io/specification
NAME = re.compile(r"zk-[a-z0-9]+(-[a-z0-9]+)*")
CODE = re.compile(r"`([^`\n]+)`")
RECIPE = re.compile(r"just ([a-z][a-z0-9-]*)")
REPO_PATH = re.compile(r"(?:\.agents|\.cargo|\.githooks|\.github|ci|crates|dist|docs)/[\w./-]+")


def frontmatter(text: str) -> dict[str, str]:
    """The top-level keys of a skill's frontmatter, a folded (`>-`) value joined to one line."""
    match = re.match(r"---\n(.*?)\n---\n", text, re.S)
    fields, key = {}, None
    for line in match.group(1).splitlines() if match else []:
        if top := re.match(r"([a-z-]+):\s*(.*)", line):
            key = top.group(1)
            fields[key] = "" if top.group(2) in (">", ">-") else top.group(2)
        elif key:
            fields[key] = f"{fields[key]} {line.strip()}".strip()
    return fields


def stale_names(root: Path, path: Path, text: str, recipes: set[str]) -> list[str]:
    where, problems = path.relative_to(root), []
    for span in CODE.findall(text):
        problems += [f"{where}: `just {name}` is not a recipe" for name in RECIPE.findall(span) if name not in recipes]
        named = REPO_PATH.match(span)
        if named and not re.search(r"[*<{…]", span) and not (root / named.group(0)).exists():
            problems.append(f"{where}: `{named.group(0)}` does not exist")
    return problems


def check(root: Path, recipes: set[str]) -> list[str]:
    agents = root / "AGENTS.md"
    text = agents.read_text(encoding="utf-8")
    problems = stale_names(root, agents, text, recipes)
    if (lines := len(text.splitlines())) > AGENTS_MAX_LINES:
        problems.append(f"AGENTS.md: {lines} lines > {AGENTS_MAX_LINES}: move a procedure to a skill (zk-rules skill)")
    skills = sorted(p for p in (root / ".agents/skills").iterdir() if p.is_dir())
    for skill in skills:
        path, name = skill / "SKILL.md", skill.name
        if not path.is_file():
            problems.append(f".agents/skills/{name}: no SKILL.md")
            continue
        body = path.read_text(encoding="utf-8")
        fields = frontmatter(body)
        description = fields.get("description", "")
        if fields.get("name") != name or not NAME.fullmatch(name):
            problems.append(f"{name}: frontmatter `name` must equal the folder, and match {NAME.pattern}")
        if "Use when" not in description or len(description) > DESCRIPTION_MAX:
            problems.append(f"{name}: the description needs a \"Use when\" and at most {DESCRIPTION_MAX} characters")
        if (lines := len(body.splitlines())) > SKILL_MAX_LINES:
            problems.append(f"{name}: {lines} lines > {SKILL_MAX_LINES}: move reference material to a file beside it")
        if f".agents/skills/{name}/SKILL.md" not in text:
            problems.append(f"{name}: not in the table in AGENTS.md")
        link, target = root / ".claude/skills" / name, f"../../.agents/skills/{name}"
        if not link.is_symlink() or os.readlink(link) != target:
            problems.append(f"{name}: Claude Code needs the link: ln -s {target} .claude/skills/{name}")
        problems += stale_names(root, path, body, recipes)
    names = {skill.name for skill in skills}
    for link in sorted((root / ".claude/skills").iterdir()):
        if link.name not in names:
            problems.append(f".claude/skills/{link.name}: no such skill in .agents/skills")
    return problems


def selftest() -> int:
    good = "---\nname: zk-x\ndescription: >-\n  Does x.\n  Use when x.\n---\n\nRun `just lint`, read `docs/a.md`.\n"
    row = "`.agents/skills/zk-x/SKILL.md`\n"
    cases = [  # (name, AGENTS.md, SKILL.md, expected fragment or None)
        ("clean", row, good, None),
        ("AGENTS.md too long", row + "x\n" * AGENTS_MAX_LINES, good, "move a procedure to a skill"),
        ("skill too long", row, good + "x\n" * SKILL_MAX_LINES, "move reference material"),
        ("wrong name", row, good.replace("zk-x", "zk-y"), "must equal the folder"),
        ("no trigger", row, good.replace("Use when x.", ""), "Use when"),
        ("no frontmatter", row, "Run it.\n", "must equal the folder"),
        ("unlisted skill", "nothing\n", good, "not in the table"),
        ("stale recipe", row + "`just gone`\n", good, "`just gone` is not a recipe"),
        ("stale path", row, good.replace("docs/a.md", "docs/gone.md"), "`docs/gone.md` does not exist"),
    ]
    failures = []

    def run(name: str, agents: str, skill: str, expected: str | None, break_tree=None) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for directory in (".agents/skills/zk-x", ".claude/skills", "docs"):
                (root / directory).mkdir(parents=True)
            (root / "docs/a.md").touch()
            (root / "AGENTS.md").write_text(agents, encoding="utf-8")
            (root / ".agents/skills/zk-x/SKILL.md").write_text(skill, encoding="utf-8")
            (root / ".claude/skills/zk-x").symlink_to("../../.agents/skills/zk-x")
            if break_tree:
                break_tree(root)
            problems = check(root, {"lint"})
        if (expected is None and problems) or (expected and not any(expected in p for p in problems)):
            failures.append(f"{name}: expected {expected!r}, got {problems}")

    for case in cases:
        run(*case)
    run("missing link", row, good, "Claude Code needs the link", lambda r: (r / ".claude/skills/zk-x").unlink())
    run("dangling link", row, good, "no such skill", lambda r: (r / ".claude/skills/zk-z").symlink_to("gone"))
    for failure in failures:
        print(f"agent-docs selftest: {failure}", file=sys.stderr)
    print(f"agent-docs selftest: {'FAILED' if failures else 'ok'}")
    return bool(failures)


def main() -> int:
    if sys.argv[1:] == ["--selftest"]:
        return selftest()
    summary = subprocess.run(["just", "--summary"], cwd=ROOT, check=True, capture_output=True, text=True).stdout
    problems = check(ROOT, set(summary.split()))
    for problem in problems:
        print(f"agent-docs: {problem}", file=sys.stderr)
    if not problems:
        print("agent-docs: ok")
    return bool(problems)


if __name__ == "__main__":
    sys.exit(main())
