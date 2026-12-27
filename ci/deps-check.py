#!/usr/bin/env python3
"""What is pinned here and has a newer release (`just deps-check`, a step of every release: zk-release skill).

  python3 ci/deps-check.py             report: area, name, pinned -> newest, kind, age
  python3 ci/deps-check.py --selftest  version ordering, kinds and the minimum age

Covers the direct crates (vendored ones included), what `cargo update` would change in Cargo.lock, the Rust toolchain,
Zig, libghostty-vt, ConPTY, the bundled fonts, the GitHub Actions, the pinned CI tools and the CI images with their
pinned git and shells. A release younger than `global-min-publish-age` (.cargo/config.toml) is listed as waiting and
is not to be taken yet; one that ci/deps-held.toml holds back, or that was
taken early, is listed with its reason. It changes nothing and exits 0 whatever it lists; it fails when a source cannot be read.
Needs the network, cargo and `gh` signed in.
"""
import json
import re
import subprocess
import sys
import tomllib
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from email.utils import parsedate_to_datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Versions of the cargo tools: justfile variable -> crate.
TOOL_VARS = {
    "CARGO_MUTANTS_VERSION": "cargo-mutants",
    "NEXTEST_VERSION": "cargo-nextest",
    "BINDGEN_CLI_VERSION": "bindgen-cli",
    "CARGO_DENY_VERSION": "cargo-deny",
    "CARGO_ABOUT_VERSION": "cargo-about",
    "CARGO_XWIN_VERSION": "cargo-xwin",
}
TOOL_PIN = re.compile(r"\b(just|sccache|cargo-(?:nextest|mutants|deny|about|xwin)|bindgen-cli)@=?(\d[\w.]*)")
ACTION = re.compile(r"uses:\s*([\w.-]+/[\w.-]+)[\w./-]*@[0-9a-f]{40}\s*#\s*(v[\w.]+)")


def key(version: str) -> tuple[int, ...]:
    return tuple(int(n) for n in re.findall(r"\d+", version.split("+")[0]))


def stable(version: str) -> bool:
    return "-" not in version.split("+")[0]


def kind(old: str, new: str, cargo: bool = False) -> str:
    """major, minor or patch; for a crate a change of its first non-zero part is major too (0.8 -> 0.9)."""
    a, b = key(old), key(new)
    at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    if cargo and at == next((i for i, x in enumerate(a) if x), 0):
        return "major"
    return ("major", "minor", "patch")[min(at, 2)]


def pick(versions: list[tuple[str, datetime]], current: str, now: datetime, min_age: timedelta):
    """(newest release above `current` old enough to take, newest above that still too young), each (v, date) or None."""
    newer = sorted(((v, d) for v, d in versions if stable(v) and key(v) > key(current)), key=lambda e: key(e[0]))
    old = [e for e in newer if now - e[1] >= min_age]
    take = old[-1] if old else None
    young = newer[-1] if newer and newer[-1] != take else None
    return take, young


def split_held(versions: list[tuple[str, datetime]], current: str, lines: list[str]):
    """(the releases on no held line, the newest release above `current` on one or None)."""
    on = lambda v: any(key(v)[: len(key(line))] == key(line) for line in lines)
    newer = [e for e in versions if on(e[0]) and stable(e[0]) and key(e[0]) > key(current)]
    return [e for e in versions if not on(e[0])], max(newer, key=lambda e: key(e[0]), default=None)


def min_age(root: Path) -> timedelta:
    value = tomllib.loads((root / ".cargo/config.toml").read_text())["registry"]["global-min-publish-age"]
    number, unit = value.split()
    return timedelta(**{unit.rstrip("s") + "s": int(number)})


# ---- sources -----------------------------------------------------------------------------------------------------


def fetch(url: str, method: str = "GET"):
    request = urllib.request.Request(url, method=method, headers={"User-Agent": "zookeepr-deps-check"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read().decode(errors="replace"), response.headers


def gh(path: str):
    out = subprocess.run(["gh", "api", path], capture_output=True, text=True, check=False)
    if out.returncode:
        sys.exit(f"deps-check: gh api {path}: {out.stderr.strip()}")
    return json.loads(out.stdout)


def when(text: str) -> datetime:
    date = datetime.fromisoformat(text)
    return date if date.tzinfo else date.replace(tzinfo=timezone.utc)


def crate_versions(name: str) -> list[tuple[str, datetime]]:
    low = name.lower()
    prefix = {1: "1", 2: "2", 3: f"3/{low[:1]}"}.get(len(low), f"{low[:2]}/{low[2:4]}")
    lines = [json.loads(line) for line in fetch(f"https://index.crates.io/{prefix}/{low}")[0].splitlines()]
    # Entries without `pubtime` are old ones: older than any minimum age.
    return [(e["vers"], when(e.get("pubtime", "2000-01-01T00:00:00Z"))) for e in lines if not e["yanked"]]


def github_releases(repo: str, tag_prefix: str = "v") -> list[tuple[str, datetime]]:
    return [
        (r["tag_name"].removeprefix(tag_prefix), when(r["published_at"]))
        for r in gh(f"repos/{repo}/releases?per_page=50")
        if not (r["prerelease"] or r["draft"]) and re.match(rf"{tag_prefix}\d", r["tag_name"])
    ]


def listed_tarballs(listing: str, base: str, pattern: str, current: str) -> list[tuple[str, datetime]]:
    """The versions of a download directory above `current`, each dated by its file's Last-Modified."""
    found = {m.group(1): m.group(0) for m in re.finditer(pattern, fetch(listing)[0])}
    return [
        (version, parsedate_to_datetime(fetch(base + name, "HEAD")[1]["Last-Modified"]))
        for version, name in found.items()
        if key(version) > key(current)
    ]


# ---- what is pinned ----------------------------------------------------------------------------------------------


def direct_crates(root: Path) -> list[tuple[str, str]]:
    """(name, locked version) of every registry crate a workspace member names, and of the vendored ones."""
    out = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=root, capture_output=True, text=True, check=True
    )
    meta = json.loads(out.stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    members = set(meta["workspace_members"])
    ids = {d["pkg"] for n in meta["resolve"]["nodes"] if n["id"] in members for d in n["deps"]}
    ids |= {i for i, p in packages.items() if "/vendor/" in p["manifest_path"].replace("\\", "/")}
    return sorted({(packages[i]["name"], packages[i]["version"]) for i in ids - members})


def lock_changes(root: Path, early: set[str]) -> list[str]:
    """What `cargo update` would change now: compatible updates, and locked versions that are still too young. The crates
    of `early` are left as they are: a manifest asks for them, and cargo takes back no version that is too young."""
    specs = []
    if early:
        locked = tomllib.loads(read(root, "Cargo.lock"))["package"]
        specs = [f"{p['name']}@{p['version']}" for p in locked if "source" in p and p["name"] not in early]
    out = subprocess.run(
        ["cargo", "update", "--dry-run", "--color", "never", *specs], cwd=root, capture_output=True, text=True, check=True
    )
    verbs = ("Updating ", "Downgrading ", "Adding ", "Removing ")
    return [
        line.strip() for line in out.stderr.splitlines()
        if line.strip().startswith(verbs) and "crates.io index" not in line
    ]


def read(root: Path, *globs: str) -> str:
    return "\n".join(p.read_text(encoding="utf-8") for g in globs for p in sorted(root.glob(g)))


def pins(root: Path) -> list[tuple]:
    """(area, name, pinned, cargo semantics, fetcher of the released (version, date) pairs)."""
    just = read(root, "justfile")
    var = dict(re.findall(r'^(?:export )?(\w+) := "([^"]*)"', just, re.M))
    workflows = read(root, ".github/workflows/*.yml", ".github/actions/*/action.yml")
    images = read(root, "ci/images/*/Dockerfile*")
    found = [("crate", name, v, True, lambda n=name: crate_versions(n)) for name, v in direct_crates(root)]

    channel = tomllib.loads(read(root, "rust-toolchain.toml"))["toolchain"]["channel"]

    def zig():
        index = json.loads(fetch("https://ziglang.org/download/index.json")[0])
        return [(v, when(e["date"])) for v, e in index.items() if v != "master"]

    def ghostty():
        tags = [r["ref"].removeprefix("refs/tags/") for r in gh("repos/ghostty-org/ghostty/git/matching-refs/tags/vt-")]
        return [
            (t.removeprefix("vt-"), when(gh(f"repos/ghostty-org/ghostty/commits/{t}")["commit"]["committer"]["date"]))
            for t in tags if stable(t.removeprefix("vt-")) and key(t) > key(var["GHOSTTY_VT_VERSION"])
        ]

    def conpty():
        asset = re.compile(r"Microsoft\.Windows\.Console\.ConPTY\.([\d.]+)\.nupkg")
        return [
            (m.group(1), when(r["published_at"]))
            for r in gh("repos/microsoft/terminal/releases?per_page=30") if not r["prerelease"]
            for a in r["assets"] if (m := asset.fullmatch(a["name"]))
        ]

    found += [
        ("toolchain", "rust", channel, False, lambda: github_releases("rust-lang/rust", "")),
        ("toolchain", "zig", re.search(r'ZIG_VERSION: "([^"]+)"', workflows).group(1), False, zig),
        ("library", "libghostty-vt", var["GHOSTTY_VT_VERSION"], False, ghostty),
        ("library", "ConPTY", var["CONPTY_VERSION"], False, conpty),
    ]

    fonts = tomllib.loads(read(root, "licenses/fonts.toml"))["font"]
    for repo, tag in sorted({re.search(r"github\.com/([^/]+/[^/]+)/releases/download/([^/]+)/", f["archive"]).groups() for f in fonts}):
        found.append(("font", repo, tag.removeprefix("v"), False, lambda r=repo: github_releases(r)))

    for repo, tag in sorted(set(ACTION.findall(workflows))):
        found.append(("action", repo, tag.removeprefix("v"), False, lambda r=repo: github_releases(r)))

    tools = set(TOOL_PIN.findall(workflows)) | {(tool, var[v]) for v, tool in TOOL_VARS.items() if v in var}
    for name, version in sorted(tools):
        found.append(("tool", name, version, True, lambda n=name: crate_versions(n)))
    actionlint = re.search(r"install actionlint.*?version=([\d.]+)", workflows, re.S).group(1)
    found.append(("tool", "actionlint", actionlint, False, lambda: github_releases("rhysd/actionlint")))

    git = re.search(r"latest\) GIT_VERSION=([\d.]+)", images).group(1)
    arg = dict(re.findall(r"^ARG (\w+)_VERSION=([\d.]+)", images, re.M))
    gnu, zsh, kernel = "https://ftp.gnu.org/gnu/bash/", "https://www.zsh.org/pub/", "https://mirrors.edge.kernel.org/pub/software/scm/git/"
    found += [
        ("image", "git (git-matrix)", git, False,
         lambda: listed_tarballs(kernel, kernel, r"git-(\d+\.\d+\.\d+)\.tar\.xz", git)),
        ("image", "bash", arg["BASH"], False,
         lambda: listed_tarballs(gnu, gnu, r"bash-(\d+\.\d+(?:\.\d+)?)\.tar\.gz", arg["BASH"])),
        ("image", "zsh", arg["ZSH"], False,
         lambda: listed_tarballs(zsh, zsh, r"zsh-(\d+\.\d+(?:\.\d+)?)\.tar\.xz", arg["ZSH"])),
        ("image", "fish", arg["FISH"], False, lambda: github_releases("fish-shell/fish-shell", "")),
        # PowerShell's LTS line only: a newer minor is not one.
        ("image", "pwsh LTS", arg["PWSH"], False, lambda: [
            e for e in github_releases("PowerShell/PowerShell") if key(e[0])[:2] == key(arg["PWSH"])[:2]
        ]),
    ]
    return found


def stale_images(root: Path, now: datetime) -> list[tuple]:
    """A pinned `name:tag@sha256:` whose tag on Docker Hub has another digest now."""
    text = read(root, "ci/images/*/Dockerfile*", ".github/workflows/*.yml")
    rows = []
    for name, tag, digest in sorted(set(re.findall(r"\b(ubuntu):([\w.]+)@(sha256:[0-9a-f]{64})", text))):
        hub = json.loads(fetch(f"https://hub.docker.com/v2/repositories/library/{name}/tags/{tag}")[0])
        if hub["digest"] != digest:
            age = now - when(hub["last_updated"])
            rows.append(("image", f"{name}:{tag}", digest[7:19], hub["digest"][7:19], "rebuild", age))
    return rows


# ---- report ------------------------------------------------------------------------------------------------------


def report(root: Path) -> None:
    now, age = datetime.now(timezone.utc), min_age(root)
    wanted = pins(root)
    with ThreadPoolExecutor(8) as pool:
        released = list(pool.map(lambda p: p[4](), wanted))
    kept = tomllib.loads(read(root, "ci/deps-held.toml"))
    held, early = kept.get("held", []), kept.get("early", [])
    idle = {(h["name"], h["line"]) for h in held}
    rows, waiting, back, current = [], [], [], 0
    fresh = {e["name"]: dict(crate_versions(e["name"]))[e["version"]] + age > now for e in early}
    for (area, name, pinned, cargo, _), versions in zip(wanted, released):
        for h in (h for h in held if h["name"] == name):
            versions, newest = split_held(versions, pinned, [h["line"]])
            if newest:
                idle.discard((name, h["line"]))
                back.append((area, name, pinned, newest[0], kind(pinned, newest[0], cargo), now - newest[1], h["why"]))
        take, young = pick(versions, pinned, now, age)
        if take:
            rows.append((area, name, pinned, take[0], kind(pinned, take[0], cargo), now - take[1]))
        if young:
            waiting.append((area, name, pinned, young[0], kind(pinned, young[0], cargo), now - young[1]))
        current += not (take or young)
    for row in stale_images(root, now):
        (rows if row[5] >= age else waiting).append(row)

    def table(title: str, lines: list[tuple]) -> None:
        print(f"\n{title}")
        cells = [(a, n, f"{p} -> {v}", k, f"{d.days} d", *why) for a, n, p, v, k, d, *why in sorted(lines)]
        width = [max(map(len, column)) for column in zip(*cells)]
        for c in cells:
            print("  " + "  ".join(t.ljust(w) for t, w in zip(c, width)).rstrip())
        if not cells:
            print("  nothing")

    table(f"Outdated (released at least {age.days} days ago)", rows)
    table("Waiting (too young to take)", waiting)
    table("Held back (ci/deps-held.toml)", back)
    for name, line in sorted(idle):
        print(f"  {name} {line} holds nothing back any more: remove it from ci/deps-held.toml")
    if early:
        print("\nTaken early (ci/deps-held.toml)")
    for e in early:
        print(f"  {e['name']} {e['version']}  {e['why']}")
        if not fresh[e["name"]]:
            print("    old enough now: remove it from ci/deps-held.toml")
    print("\nCargo.lock, what `cargo update` would change (compatible versions; a downgrade is a locked one too young):")
    for line in lock_changes(root, {name for name, is_fresh in fresh.items() if is_fresh}) or ["nothing"]:
        print("  " + line)
    print(f"\n{current} of {len(wanted)} pins have nothing newer.")


def selftest() -> None:
    now = when("2026-01-20T00:00:00Z")
    day = lambda d: when(f"2026-01-{d:02}T00:00:00Z")
    versions = [("1.9.0", day(1)), ("1.10.0", day(5)), ("1.11.0", day(18)), ("2.0.0-rc1", day(1)), ("1.2.0", day(19))]
    take, young = pick(versions, "1.9.0", now, timedelta(days=7))
    assert (take[0], young[0]) == ("1.10.0", "1.11.0"), (take, young)
    assert pick(versions, "1.11.0", now, timedelta(days=7)) == (None, None)
    assert pick([("1.10.0+spec-1.1.0", day(13))], "1.9.0", now, timedelta(days=7))[0][0] == "1.10.0+spec-1.1.0"
    lines = [("5.19.0", day(1)), ("5.20.0", day(2)), ("6.0.0", day(3)), ("6.7.0", day(19)), ("60.0.0", day(4))]
    free, back = split_held(lines, "5.19.0", ["6"])
    assert ([v for v, _ in free], back[0]) == (["5.19.0", "5.20.0", "60.0.0"], "6.7.0"), (free, back)
    assert split_held(lines, "6.7.0", ["6"])[1] is None
    kinds = [kind("0.8.9", "0.9.1", True), kind("0.8.8", "0.8.9", True), kind("1.2.3", "1.3.0", True),
             kind("0.101.0", "1.0.0", True), kind("1.25.1", "1.26.0"), kind("5.3", "5.3.1")]
    assert kinds == ["major", "patch", "minor", "major", "minor", "patch"], kinds
    assert ACTION.findall("- uses: a/b/sub@" + "0" * 40 + " # v1.2.3") == [("a/b", "v1.2.3")]
    assert TOOL_PIN.findall("tool: just@1.59.0,cargo-deny@0.22.3\ncrates: cargo-nextest@=0.9.152") == [
        ("just", "1.59.0"), ("cargo-deny", "0.22.3"), ("cargo-nextest", "0.9.152")]
    print("deps-check --selftest: ok")


if __name__ == "__main__":
    if sys.argv[1:] == ["--selftest"]:
        selftest()
    elif not sys.argv[1:]:
        report(ROOT)
    else:
        sys.exit("usage: deps-check.py [--selftest]")
