#!/usr/bin/env python3
"""What a change needs tested: the one map from changed files to tests, for an agent's last run and for CI.

  python3 ci/affected.py plan [BASE]       the plan of `just test-affected`, as shell assignments (default base: where
                                           the branch left origin/main; uncommitted and new files count)
  python3 ci/affected.py ci BASE HEAD --event EVENT --draft true|false
                                           the outputs of ci.yml's `changes` job (also appended to $GITHUB_OUTPUT)
  python3 ci/affected.py --selftest

The unit is the crate, as cargo's dependencies and the programs the tests start have it, so no file needs a rule of its own
(a map by module missed the test of 6 of 15 fixes, REGRESSIONS):
  - code of the app: every test but those of the core's own package, which never see the app;
  - code of another crate, or the build: every test. The app, the journeys and the UI suite run real cores;
  - a test: its target, its journey, or the UI suite; a design source or an asset: the UI suite;
  - the installers: their own tests, and the app's that cut them short.
It leaves out what a release runs besides (the `_full` journeys) and Windows. Everything runs on a pull request that is ready
for review and on `main`, and once more, at nightly scale, for a release (DECISIONS 2026-12-25 "Development speed").

CI (`ci`): outputs `code`, `full`, `windows`, `wsl`, `ui`, `mutants` (true or false), `int` and `e2e` (`all`, `none` or
names).
  - documentation only: every one is false or none. `*.md` outside crates/ (include_str! sources, test data) and licenses/
    (embedded notices), other than docs/ROADMAP.md (the UI suite reads it), and no quarantine entry (its cap needs the
    test bundle);
  - a draft pull request: what is said above; Windows only for platform code; no release build;
  - a draft that changes FULL files (the build, the toolchain, CI itself, the packages), a pull request ready for review, a
    push or a dispatch: everything. `wsl` (the WSL1 journeys) on a pull request only for WSL-relevant code (WSL);
    `mutants` (the gate over ci/mutants-critical.txt) on a pull request that is ready.
"""
import argparse
import fnmatch
import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORE, APP, KIT = "crates/zookeepr", "crates/zookeepr-app", "crates/zookeepr-testkit"

# What a change to one of these can break is not known from its path: a draft's run is a full one too.
FULL = [
    "Cargo.lock", "Cargo.toml", "crates/*/Cargo.toml", "crates/*/build.rs", "rust-toolchain.toml", ".cargo/*", "vendor/*",
    ".config/nextest.toml", ".github/workflows/ci.yml", ".github/actions/*", "ci/nextest-archive.sh", "ci/run-archived.sh",
    "ci/as-user.sh", "ci/skips.sh", "ci/affected.py", "ci/test-areas.txt", "ci/images/*", "ci/dist*", "dist/*",
]

# The build of the tests themselves.
BUILD = ["Cargo.lock", "Cargo.toml", "rust-toolchain.toml", ".cargo/*", "vendor/*", ".config/nextest.toml"]
# What the UI suite compares with or embeds.
UI = ["assets/*", "docs/ui/*"]

# One test takes as long as all the app's others together: it cuts each script for a server, and the installer, at every
# byte. Only these write them.
SCRIPTS = ["dist/*", f"{APP}/assets/*.sh", f"{APP}/src/*ssh*", f"{APP}/src/*deploy*", f"{APP}/tests/ssh_scripts.rs", *BUILD]

# Code that compiles for one platform or talks to it: natively on Windows too, once per merge.
WINDOWS = [
    "*windows*", "*/win_*", "*/wsl*", "*conpty*", "*/tray_sys/*", "*/notify_sys/*", "*/sound_sys/*", "*/display_sys/*", "*/dozen.rs", f"{CORE}/src/ipc/platform/*",
    f"{KIT}/src/probe/*", "dist/install.ps1", "dist/tests/install_ps1.Tests.ps1", "ci/win.sh", "ci/*.ps1",
]

# What runs in or talks to a distro, the WSL tests and their CI.
WSL = [
    f"{APP}/src/wsl*", f"{APP}/src/conn/*", f"{APP}/src/vm/deploy.rs", f"{APP}/src/vm/conn_state*", f"{APP}/src/vm/upgrade.rs",
    f"{APP}/src/e2e_control*", f"{APP}/src/vm/e2e_control*", f"{APP}/tests/int_wsl_deploy.rs",
    f"{CORE}/src/ipc/*", f"{CORE}/src/env/*", f"{CORE}/src/layout/*", f"{CORE}/src/core/keeper.rs", f"{CORE}/src/core/idle.rs",
    f"{CORE}/src/core/boot.rs", f"{CORE}/src/core/startup*", f"{CORE}/src/core/restart*", f"{CORE}/src/resume/*",
    "crates/zookeepr-proto/*", f"{KIT}/src/wsl*", f"{KIT}/tests/e2e_wsl*", f"{KIT}/tests/wsl/*", "Cargo.lock", "ci/wsl/*",
    "ci/affected.py", "justfile", ".github/workflows/ci.yml", ".github/workflows/e2e-nightly.yml",
]


def hit(globs: list, path: str) -> bool:
    return any(fnmatch.fnmatchcase(path, g) for g in globs)


def docs_only(files: list) -> bool:
    return bool(files) and all(
        f.endswith(".md") and not f.startswith(("crates/", "licenses/")) and f != "docs/ROADMAP.md" for f in files)


def test_targets(root: Path = ROOT) -> list:
    """(source path, package directory, target name) of every integration target, as cargo finds them; without cargo, since
    CI's `changes` job has no toolchain. `just test-policy` compares it with `cargo metadata`."""
    found = []
    for manifest in sorted(root.glob("crates/*/Cargo.toml")):
        package = manifest.parent.relative_to(root).as_posix()
        named = {f"{package}/{t.get('path', 'tests/' + t['name'] + '.rs')}": t["name"]
                 for t in tomllib.loads(manifest.read_text(encoding="utf-8")).get("test", [])}
        for path in [*manifest.parent.glob("tests/*.rs"), *manifest.parent.glob("tests/*/main.rs")]:
            named.setdefault(path.relative_to(root).as_posix(), path.parent.name if path.name == "main.rs" else path.stem)
        found += [(src, package, name) for src, name in sorted(named.items())]
    return found


def changed_targets(files: list, targets: list, read) -> set:
    """The targets a changed test file belongs to: its own, or those whose root file declares its directory as a module."""
    found = set()
    for f in files:
        m = re.match(r"(crates/[^/]+)/tests/([^/]+)(/?)", f)
        if not m:
            continue
        stem = m.group(2).removesuffix(".rs")
        for src, package, name in targets:
            if package != m.group(1):
                continue
            own = src == f or Path(src).parent.as_posix() == f"{m.group(1)}/tests/{stem}" or Path(src).stem == stem
            if own or (m.group(3) and re.search(rf"\bmod {re.escape(stem)};", read(src))):
                found.add(name)
    return found


def select(files: list, targets: list, read) -> dict:
    """{"int": target names or ["all"], "e2e": journey numbers or ["all"], "ui", "scripts", "installers", "windows": bool}."""
    ints, journeys, ui = set(), set(), any(hit(UI, f) for f in files)
    for f in files:
        if hit(BUILD, f) or re.match(r"crates/[^/]+/(?!tests/)", f):
            ui = True
            journeys.add("all")
            app = f.startswith(f"{APP}/") and not f.endswith("/Cargo.toml")
            ints |= {name for _, package, name in targets if package != CORE} if app else {"all"}
        elif m := re.match(rf"{KIT}/tests/journeys/(?:e2e_(\d+))?", f):
            journeys.add(m.group(1) or "all")
        elif f.startswith(f"{APP}/tests/ui/"):
            ui = True
        elif f.startswith("dist/"):
            ints.add("ssh_scripts")
    ints |= changed_targets(files, targets, read)
    ints = {"all"} if "all" in ints else {n for n in ints if n != "ui" and not n.startswith(("fast_", "e2e_"))}
    return {"int": sorted(ints), "e2e": ["all"] if "all" in journeys else sorted(journeys), "ui": ui,
            "scripts": any(hit(SCRIPTS, f) for f in files), "installers": any(f.startswith("dist/") for f in files),
            "windows": any(hit(WINDOWS, f) for f in files)}


def ci_outputs(files: list, event: str, draft: bool, quarantined: bool, chosen) -> dict:
    """The outputs of the `changes` job. `chosen(files)` is asked only for a draft's partial run."""
    pull = event == "pull_request"
    out = dict.fromkeys(("code", "full", "windows", "wsl", "ui", "mutants"), False) | {"int": "none", "e2e": "none"}
    if pull and docs_only(files) and not quarantined:
        pass
    elif not pull or not draft or any(hit(FULL, f) for f in files):
        out |= {"code": True, "full": True, "windows": True, "ui": True, "int": "all", "e2e": "all",
                "wsl": not pull or any(hit(WSL, f) for f in files), "mutants": pull and not draft}
    else:
        got = chosen(files)
        out |= {"code": True, "windows": got["windows"], "ui": got["ui"], "int": " ".join(got["int"]) or "none",
                "e2e": " ".join(n if n == "all" else f"E2E-{n}" for n in got["e2e"]) or "none"}
    return {k: v if isinstance(v, str) else str(v).lower() for k, v in out.items()}


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def read_source(path: str) -> str:
    return (ROOT / path).read_text(encoding="utf-8")


def chosen_here(files: list) -> dict:
    return select(files, test_targets(), read_source)


def plan(base: str | None) -> int:
    if base is None:
        found = subprocess.run(["git", "merge-base", "HEAD", "origin/main"], cwd=ROOT, capture_output=True, text=True)
        base = found.stdout.strip() or "HEAD"
    # `--no-renames` lists both sides of a move.
    files = sorted(set((git("diff", "--no-renames", "--name-only", base) + git("ls-files", "--others", "--exclude-standard")).split("\n")) - {""})
    got = chosen_here(files)
    code = any(f.startswith("crates/") or hit(BUILD, f) for f in files)
    print(f"files={len(files)} unit={int(code)} windows={int(got['windows'])}")
    print(f"ui={int(got['ui'])} scripts={int(got['scripts'])} installers={int(got['installers'])}")
    print(f"int='{' '.join(got['int'])}'")
    print(f"e2e='{' '.join(got['e2e'])}'")
    return 0


# Fixes whose test did not run for a change to the code it was in, or was found missing by a review: (the fix, its sources,
# its tests). A test missed again gets its line here.
REGRESSIONS = [
    ("0ad35a3b a stopped distro stays stopped", [f"{APP}/src/ui/root/links.rs"], "ui:root_wiring"),
    ("4e61f64e a sleeping computer looks at nothing", [f"{CORE}/src/ipc/hub/apps.rs"], "int:agent_unread"),
    ("4e61f64e, its marks", [f"{CORE}/src/term/registry_attach.rs"], "int:agent_unread"),
    ("f07dae35 a stop no server answers", [f"{APP}/src/ui/root/quit_stop.rs"], "ui:server_state ui:close"),
    ("7edf3457 what a removal leaves in a distro", [f"{APP}/assets/wsl-deploy.sh"], "int:int_wsl_deploy"),
    ("7edf3457 what a removal leaves on a server", [f"{APP}/assets/ssh-remove.sh"], "int:ssh_scripts e2e:41"),
    ("fa49810e an app that cannot answer", [f"{CORE}/src/ipc/hub/asks.rs"], "int:cli_worktree ui:app_asks"),
    ("fa49810e a tab moved by a command", [f"{APP}/src/vm/tabs.rs"], "ui:app_asks"),
    ("84a32e14 the rail takes no keys", [f"{APP}/src/ui/rail.rs"], "ui:servers ui:key_focus"),
    ("930872fa a repeated change is told again", [f"{APP}/src/vm/app_asks.rs"], "ui:app_asks"),
    ("a6865da5 no press takes the keys", [f"{APP}/src/ui/root/render.rs"], "ui:key_focus"),
    ("a6865da5 an open older app finds its update", [f"{CORE}/src/update/mod.rs"], "int:app_update"),
    ("e64f15b4 small pictures stay clear", [f"{APP}/src/ui/picture.rs"], "ui:settings"),
    ("8cfa9d11 rows of a terminal that grows", [f"{CORE}/src/pty/mod.rs"], "int:pty_windows int:term_session"),
    ("8cfa9d11 its mirror", ["crates/zookeepr-vt/src/terminal.rs"], "int:options ui:term_view"),
    ("1618a12e the focus never ends nowhere", [f"{APP}/src/ui/root/servers.rs"], "ui:lost_focus e2e:38"),
    ("5e59063b two environments on one core", [f"{APP}/src/conn/env.rs"], "int:ssh_connect int:ssh_remove e2e:40"),
    ("f9e0fd19 a shown session survives a downgrade", ["crates/zookeepr-proto/src/model.rs"], "int:resume_stopped"),
    ("f9e0fd19 what the uninstaller passes on", ["dist/install.sh"], "int:ssh_scripts"),
    ("3c9e4920 conversations by their file", [f"{CORE}/src/resume/plan.rs"], "int:resume_stopped"),
    ("e7f1111c no tooltip for Ctrl alone", [f"{APP}/src/ui/terminal_view/links.rs"], "ui:term_view"),
    ("alpha 6: a control cut in a narrow window", [f"{APP}/src/ui/settings.rs"], "ui:narrow"),
    ("alpha 6: a shared tab was live on one computer", [f"{CORE}/src/term/owner.rs"], "e2e:41"),
    ("alpha 7: an upload", [f"{APP}/src/ui/root/send.rs"], "ui:server_files int:ssh_upload"),
    ("alpha 7: an upload's file", [f"{CORE}/src/term/uploads.rs"], "int:ssh_upload"),
]


def selftest() -> int:
    bad = []

    def check(cond: bool, what: str) -> None:
        if not cond:
            bad.append(what)

    targets = [("crates/zookeepr/tests/durability.rs", CORE, "durability"), ("crates/zookeepr/tests/upgrade.rs", CORE, "upgrade"),
               ("crates/zookeepr-app/tests/package.rs", APP, "ssh_package"), ("crates/zookeepr-app/tests/ui/main.rs", APP, "ui"),
               ("crates/zookeepr-app/tests/fast_config.rs", APP, "fast_config"),
               ("crates/zookeepr-testkit/tests/e2e_journeys.rs", KIT, "e2e_journeys"), ("crates/zookeepr-testkit/tests/kit.rs", KIT, "kit")]
    sources = {"crates/zookeepr/tests/durability.rs": "mod cli_home;\n"}

    def pick(*files):
        got = select(list(files), targets, lambda p: sources.get(p, ""))
        return got["int"], got["e2e"], got["ui"]

    whole, nothing = (["all"], ["all"], True), ([], [], False)
    check(pick(f"{APP}/src/ui/tabs/strip.rs") == (["kit", "ssh_package"], ["all"], True), "the app: all but the core's own tests")
    check(pick(f"{APP}/assets/wsl-deploy.sh")[2], "what the app embeds is its code")
    for f in (f"{CORE}/src/pty/unix.rs", f"{CORE}/src/skill/SKILL.md", "crates/zookeepr-proto/src/lib.rs", f"{KIT}/src/lib.rs",
              f"{APP}/Cargo.toml", "Cargo.lock", ".config/nextest.toml", "crates/a-new-one/src/lib.rs"):
        check(pick(f) == whole, f"everything for {f}")
    check(pick(f"{APP}/src/a.rs", f"{CORE}/src/a.rs") == whole, "the wider of two")
    check(pick("docs/ui/ui-spec.toml") == ([], [], True), "the spec is the UI suite's")
    check(pick("docs/PLAN.md", "ci/win.sh") == nothing, "a document needs nothing")
    check(pick(f"{CORE}/tests/durability.rs") == (["durability"], [], False), "a changed test runs itself")
    check(pick(f"{CORE}/tests/cli_home/mod.rs")[0] == ["durability"], "a shared helper runs the targets that declare it")
    check(pick(f"{APP}/tests/package.rs")[0] == ["ssh_package"], "a target named otherwise than its file")
    check(pick(f"{KIT}/tests/journeys/e2e_38_server.rs") == ([], ["38"], False), "a changed journey runs itself")
    check(pick(f"{KIT}/tests/journeys/mod.rs")[1] == ["all"], "what the journeys share")
    check(pick(f"{APP}/tests/ui/harness/mod.rs") == ([], [], True), "a UI test")

    def outputs(files, event="pull_request", draft=False, quarantined=False):
        return ci_outputs(files, event, draft, quarantined, 
                          lambda f: select(f, targets, lambda p: sources.get(p, "")))

    docs = ["README.md", "docs/PLAN.md", "docs/testing/E2E.md", "CHANGELOG.md"]
    everything = {"code": "true", "full": "true", "windows": "true", "ui": "true", "int": "all", "e2e": "all"}
    is_full = lambda out: {k: v for k, v in out.items() if k not in ("wsl", "mutants")} == everything  # noqa: E731
    for draft in (False, True):
        check(set(outputs(docs, draft=draft).values()) == {"false", "none"}, f"documentation only (draft {draft})")
        check(is_full(outputs(docs, "push", draft)), "a push always builds")
    for code in (["docs/PLAN.md", "crates/zookeepr/src/skill/SKILL.md"], ["docs/ROADMAP.md"], ["licenses/x/NOTICE.md"],
                 ["docs/ui/ui-spec.toml"], []):
        check(is_full(outputs(code)), f"a ready pull request with code runs everything: {code}")
    check(is_full(outputs(docs, quarantined=True)), "a quarantine entry needs the bundle")
    draft = outputs([f"{KIT}/tests/journeys/e2e_38_server.rs", f"{CORE}/tests/upgrade.rs"], draft=True)
    check(draft == {"code": "true", "full": "false", "windows": "false", "wsl": "false", "ui": "false", "mutants": "false",
                    "int": "upgrade", "e2e": "E2E-38"}, f"a draft: {draft}")
    lock = ["Cargo.lock"]
    check([outputs(lock)["mutants"], outputs(lock, draft=True)["mutants"], outputs(lock, "push")["mutants"]]
          == ["true", "false", "false"], "the mutation gate runs on a ready pull request alone")
    check(outputs([f"{CORE}/src/pty/windows/spawn.rs"], draft=True)["windows"] == "true", "a draft with platform code")
    check(outputs(["docs/ROADMAP.md"], draft=True)["int"] == "none", "nothing selected is `none`, not everything")
    for f in ("Cargo.lock", "crates/zookeepr/Cargo.toml", ".github/workflows/ci.yml", "dist/install.sh"):
        check(is_full(outputs([f], draft=True)), f"a draft that changes {f} is a full run")
    for want, f in ((True, f"{APP}/src/wsl_deploy.rs"), (True, f"{CORE}/src/ipc/keepalive.rs"), (True, f"{KIT}/tests/wsl/e2e_20.rs"),
                    (True, "ci/wsl/setup.ps1"), (False, f"{APP}/src/ui/tabs.rs"), (False, f"{CORE}/src/git/status.rs")):
        check((outputs([f])["wsl"] == "true") == want, f"wsl for {f}")

    known = {"int": {name for _, _, name in test_targets()},
             "ui": set(re.findall(r"^mod (\w+);", read_source(f"{APP}/tests/ui/main.rs"), re.M)),
             "e2e": set(re.findall(r"/e2e_(\d+)", git("ls-files", f"{KIT}/tests/journeys")))}
    for fix, files, tests in REGRESSIONS:
        got = chosen_here(files)
        for test in tests.split():
            kind, _, name = test.partition(":")
            check(name in known[kind], f"{fix}: there is no {test}")
            check(got["ui"] if kind == "ui" else name in got[kind] or got[kind] == ["all"], f"{fix}: {test} is not run for {files}")

    # What the split by crate rests on: the core's own tests name nothing of the app's sources.
    for f in git("ls-files", f"{CORE}/tests/*.rs", f"{CORE}/Cargo.toml").split():
        check(not re.search(r"zookeepr_app|zookeepr-app/(src|assets|tests)", read_source(f)), f"{f} reads the app's code")

    # The patterns against the tree: one that matches nothing protects nothing.
    tracked = git("ls-files", "--cached", "--others", "--exclude-standard").split("\n")
    for g in {*FULL, *BUILD, *UI, *SCRIPTS, *WINDOWS, *WSL}:
        check(any(fnmatch.fnmatchcase(f, g) for f in tracked), f"`{g}` matches no file")

    for b in bad:
        print(f"affected: selftest: {b}", file=sys.stderr)
    if not bad:
        print("affected: selftest ok")
    return 1 if bad else 0


def main() -> int:
    if sys.argv[1:] == ["--selftest"]:
        return selftest()
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="mode", required=True)
    local = sub.add_parser("plan")
    local.add_argument("base", nargs="?")
    ci = sub.add_parser("ci")
    ci.add_argument("base")
    ci.add_argument("head")
    ci.add_argument("--event", required=True)
    ci.add_argument("--draft", required=True)
    args = ap.parse_args()
    if args.mode == "plan":
        return plan(args.base)
    files = []
    if args.event == "pull_request":
        files = [f for f in git("diff", "--no-renames", "--name-only", args.base, args.head).split("\n") if f]
    entries = subprocess.run([sys.executable, "ci/quarantine.py", "has-entries"], cwd=ROOT, check=True, capture_output=True, text=True)
    out = ci_outputs(files, args.event, args.draft == "true", entries.stdout.strip() != "entries=0", chosen_here)
    lines = "".join(f"{k}={v}\n" for k, v in out.items())
    print(lines, end="")
    if path := os.environ.get("GITHUB_OUTPUT"):
        with open(path, "a", encoding="utf-8") as f:
            f.write(lines)
    return 0


if __name__ == "__main__":
    sys.exit(main())
