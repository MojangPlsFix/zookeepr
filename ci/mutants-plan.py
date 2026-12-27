#!/usr/bin/env python3
"""Which mutants a shard of the weekly run tests (ci/mutants-gate.sh shard; D18a as amended 2026-12-27).

  python3 ci/mutants-plan.py --shard K/N --part P/M --out DIR [--list FILE]
  python3 ci/mutants-plan.py --selftest

Every mutant of the critical modules (WHOLE), and of the others the part P of M: a new part each week, so that each
mutant is reached within M weeks. A mutant's part comes from what it changes, not from its line, so that it stays in it
while code above it moves. The mutants stay in source order and are cut into N shards of about the same time (SECONDS), since
what a shard tests next to each other compiles faster and a crate costs its first build once per shard.

Writes DIR/plan.json, {"shard", "shards", "part", "parts", "total", "critical", "sampled", "mutants": [{"name", "critical"}]} with
the counts of the whole run, and DIR/mutants.toml, .cargo/mutants.toml narrowed to the shard's mutants. All shards compute the
same plan. cargo-mutants 27.1.0 tests a "delete field" mutant whatever the names it is given, so those are chosen every
week too, and a file that two shards share has its few tested twice.
"""
import argparse
import json
import re
import subprocess
import sys
import tomllib
import zlib
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WHOLE = ("ci/mutants-critical.txt", "ci/mutants-weekly.txt")
CONFIG = ROOT / ".cargo/mutants.toml"

# Seconds of one of four workers on a hosted runner (run 52146992706): per mutant, and for a crate's first build in a shard. Only
# the ratios matter.
SECONDS = {"zookeepr": 20, "zookeepr-app": 18, "zookeepr-proto": 7}
# Files and folders that cost more: caught by a target that is built for it first, or by nothing yet.
SLOW = {
    "crates/zookeepr/src/usage/http.rs": 70,
    "crates/zookeepr/src/usage/creds.rs": 50,
    "crates/zookeepr-app/src/vm/files/": 29,
    "crates/zookeepr-app/src/vm/config/": 30,
}
FIRST_BUILD = {"zookeepr": 600, "zookeepr-app": 600, "zookeepr-proto": 200}


def glob_regex(glob: str) -> str:
    """git's `:(glob)`, which ci/mutants-critical-diff.sh uses: `**/` spans directories, `*` does not."""
    return re.escape(glob).replace(r"\*\*/", "(?:.*/)?").replace(r"\*", "[^/]*")


def critical_files(text: str) -> re.Pattern:
    globs = [g for line in text.splitlines() if (g := line.split("#")[0].strip())]
    if not globs:
        raise SystemExit(f"mutants-plan: {' and '.join(WHOLE)} name no module")
    return re.compile("|".join(map(glob_regex, globs)))


def parts_of(mutants: list[dict], parts: int) -> list[int]:
    """The part of each mutant: from its name without line and column, and which one of that name it is."""
    seen, out = Counter(), []
    for m in mutants:
        what = re.sub(r"^([^:]+):\d+:\d+:", r"\1:", m["name"])
        out.append(zlib.crc32(f"{what}#{seen[what]}".encode()) % parts)
        seen[what] += 1
    return out


def seconds(mutant: dict) -> int:
    slow = (cost for path, cost in SLOW.items() if mutant["file"].startswith(path))
    return next(slow, None) or SECONDS.get(mutant["package"], 10)


def cut(mutants: list[dict], shards: int) -> list[list[dict]]:
    """`mutants`, in their order, as `shards` runs of neighbours of about equal time."""

    def fill(limit: float) -> list[list[dict]]:
        runs, cost, crates = [[]], 0, set()
        for m in mutants:
            crate = m["package"]
            more = seconds(m) + (0 if crate in crates else FIRST_BUILD.get(crate, 300))
            if runs[-1] and cost + more > limit:
                runs.append([])
                cost, crates = 0, set()
                more = seconds(m) + FIRST_BUILD.get(crate, 300)
            runs[-1].append(m)
            crates.add(crate)
            cost += more
        return runs

    low, high = 0, sum(map(seconds, mutants)) + 3 * max(FIRST_BUILD.values())
    while high - low > 1:
        middle = (low + high) // 2
        low, high = (low, middle) if len(fill(middle)) <= shards else (middle, high)
    runs = fill(high)
    return runs + [[]] * (shards - len(runs))


def plan(mutants: list[dict], critical: re.Pattern, shard: int, shards: int, part: int, parts: int) -> dict:
    chosen = [
        {**m, "critical": bool(critical.fullmatch(m["file"]))}
        for m, p in zip(mutants, parts_of(mutants, parts))
        if p == part or critical.fullmatch(m["file"]) or m["genre"] == "StructField"
    ]
    ncritical = sum(m["critical"] for m in chosen)
    return {
        "shard": shard, "shards": shards, "part": part, "parts": parts,
        "total": len(mutants), "critical": ncritical, "sampled": len(chosen) - ncritical,
        "mutants": [{"name": m["name"], "critical": m["critical"]} for m in cut(chosen, shards)[shard]],
    }


def config(base: str, names: list[str]) -> str:
    """The cargo-mutants configuration `base` for the mutants `names` alone."""
    keys = tomllib.loads(base)
    keys["examine_globs"] = sorted({n.split(":")[0] for n in names})
    keys["examine_re"] = [exact(n) for n in names]
    # A TOML value of these kinds is spelled as in JSON.
    return "".join(f"{k} = {json.dumps(v)}\n" for k, v in keys.items())


def exact(name: str) -> str:
    """A pattern of the Rust `regex` crate that matches `name` alone."""
    return "^" + re.sub(r"([\\.+*?()|\[\]{}^$#&\-~])", r"\\\1", name) + "$"


def fraction(text: str) -> tuple[int, int]:
    m = re.fullmatch(r"(\d+)/(\d+)", text)
    if not m or int(m[1]) >= int(m[2]):
        raise argparse.ArgumentTypeError(f"{text!r} is not k/n with k < n")
    return int(m[1]), int(m[2])


def selftest() -> int:
    critical = critical_files("# why\na/src/core/**/*.rs  # deletes\na/src/x.rs\n")
    assert [bool(critical.fullmatch(f)) for f in ("a/src/core/b.rs", "a/src/core/c/d.rs", "a/src/x.rs", "a/src/xy.rs", "b/a/src/x.rs")] \
        == [True, True, True, False, False]

    def mutant(file: str, line: int, what: str, package: str = "zookeepr") -> dict:
        genre = "StructField" if what.startswith("delete field") else "FnValue"
        return {"name": f"{file}:{line}:5: {what}", "file": file, "package": package, "genre": genre}

    tree = [mutant("a/src/x.rs", i, "replace > with < in f") for i in range(40)]
    tree += [mutant("a/src/y.rs", 1, "delete field x from struct S expression in g")]
    tree += [mutant("a/src/y.rs", i, f"replace g{i % 7} -> bool with true") for i in range(400)]
    tree += [mutant("b/src/z.rs", i, f"replace h{i} -> bool with true", "zookeepr-app") for i in range(400)]
    names = lambda p: [m["name"] for m in p["mutants"]]  # noqa: E731
    weeks = []
    for part in range(4):
        shards = [plan(tree, critical, k, 6, part, 4) for k in range(6)]
        tested = [n for p in shards for n in names(p)]
        assert len(tested) == len(set(tested)) == shards[0]["critical"] + shards[0]["sampled"], "no mutant twice, none lost"
        assert all(m["name"] in tested for m in tree[:41]), "every critical mutant and deleted field every week"
        assert 130 <= shards[0]["sampled"] <= 270 and shards[0]["total"] == len(tree), shards[0]["sampled"]
        weeks.append(set(tested))
        crates = [{n[0] for n in names(p)} for p in shards]
        assert sum(len(c) == 2 for c in crates) <= 1, "at most one shard builds both crates"
    assert set.union(*weeks) == {m["name"] for m in tree}, "all weeks together test everything"
    moved = [{**m, "name": re.sub(r":(\d+):", lambda n: f":{int(n[1]) + 9}:", m["name"], count=1)} for m in tree]
    assert parts_of(moved, 4) == parts_of(tree, 4), "a line added above changes no part"
    assert sum(len(p) for p in cut(tree[:3], 5)) == 3, "more shards than mutants"
    assert exact("a.rs:1:2: replace <impl F for G>::h -> Vec<u8> with vec![1 + *x]") \
        == r"^a\.rs:1:2: replace <impl F for G>::h \-> Vec<u8> with vec!\[1 \+ \*x\]$"
    got = tomllib.loads(config('gitignore = true\nexamine_globs = ["all"]\nexclude_globs = ["x"]\n', [tree[0]["name"]]))
    assert got == {"gitignore": True, "examine_globs": ["a/src/x.rs"], "exclude_globs": ["x"], "examine_re": [exact(tree[0]["name"])]}
    assert "examine_globs" in tomllib.loads(CONFIG.read_text()), "what `config` replaces"
    print("mutants-plan --selftest: ok")
    return 0


def main() -> int:
    if sys.argv[1:] == ["--selftest"]:
        return selftest()
    args = argparse.ArgumentParser()
    args.add_argument("--shard", type=fraction, required=True)
    args.add_argument("--part", type=fraction, required=True)
    args.add_argument("--out", type=Path, required=True)
    args.add_argument("--list", type=Path, help="a saved `cargo mutants --list --json`")
    a = args.parse_args()
    listing = a.list.read_text() if a.list else subprocess.run(
        ["cargo", "mutants", "--list", "--json"], check=True, capture_output=True, text=True).stdout
    p = plan(json.loads(listing), critical_files("\n".join((ROOT / f).read_text() for f in WHOLE)), *a.shard, *a.part)
    if not p["mutants"]:
        sys.exit(f"mutants-plan: nothing left for shard {p['shard']} of {p['shards']}: use fewer shards")
    (a.out / "plan.json").write_text(json.dumps(p))
    (a.out / "mutants.toml").write_text(config(CONFIG.read_text(), [m["name"] for m in p["mutants"]]))
    print(f"mutants-plan: shard {p['shard']} of {p['shards']}: {len(p['mutants'])} mutants of the run's {p['critical']} critical and "
          f"{p['sampled']} others (part {p['part']} of {p['parts']}), of {p['total']} in all", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
