#!/usr/bin/env python3
"""What a change needs tested: the one map from changed files to tests, for an agent's last run and for CI.

  python3 ci/affected.py plan [BASE]       the plan of `just test-affected`, as shell assignments (default base: where
                                           the branch left origin/main; uncommitted and new files count)
  python3 ci/affected.py ci BASE HEAD --event EVENT --draft true|false
                                           the outputs of ci.yml's `changes` job (also appended to $GITHUB_OUTPUT)
  python3 ci/affected.py --selftest

RULES names, for the first pattern a file matches, the suites of `just test-int` (ci/test-areas.txt) or single test
targets, the journeys and the modules of the UI suite that would notice a mistake there. A file no rule knows gets
DEFAULT. The plan is a selection: it is what finds most mistakes within a minute. Everything runs on a pull request that
is ready for review and on `main`, and once more, at nightly scale, for a release (DECISIONS 2026-12-25 "Development speed").

CI (`ci`): outputs `code`, `full`, `windows`, `wsl`, `ui`, `mutants` (true or false), `int` and `e2e` (`all`, `none` or
names).
  - documentation only: every one is false or none. `*.md` outside crates/ (include_str! sources, test data) and licenses/
    (embedded notices), other than docs/ROADMAP.md (the UI suite reads it), and no quarantine entry (its cap needs the
    test bundle);
  - a draft pull request: what RULES say; Windows only for platform code; no release build;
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

# (patterns, int suites or targets, journeys, UI modules). `*` crosses directories. UI "=" stands for the modules named
# like the file (ui_named), "*" for the whole suite.
RULES = [
    (["crates/zookeepr-proto/*"], "INT-03 int_protocol model_serde cli_contract", "03 04 11", "conn state"),
    (["crates/zookeepr-vt/*", "crates/ghostty-vt-sys/*"],
     "INT-03 term_* drop find hooks input options paint parse render render_hold text smoke", "03", "grid term term_view find"),
    ([f"{KIT}/src/sshd.rs", f"{KIT}/src/relay.rs"], "sshd_relay", "38", ""),
    ([f"{KIT}/src/wsl*"], "wsl", "", ""),
    ([f"{KIT}/src/*"], "kit helpers fake_harness kit_app_driver int_isolation", "01 03 30", ""),

    ([f"{CORE}/src/pty/*", f"{CORE}/src/term/*", f"{CORE}/src/exec/*"], "pty", "03 32 41", ""),
    ([f"{CORE}/src/env/*"], "INT-07 env_probe pty_unix agent_launch", "03 33", ""),
    ([f"{CORE}/src/resume/*"], "resume_* codex_session durability", "04 05 16 32", ""),
    ([f"{CORE}/src/agent/update/*", f"{CORE}/src/ipc/agent_update.rs"], "agent_update session_update", "37", ""),
    ([f"{CORE}/src/agent/*", f"{CORE}/src/status/*", f"{CORE}/src/ipc/agent_*"],
     "agent_* hooks_shared notify_timeline fake_harness cli_agent", "01 02 12 15", ""),
    ([f"{CORE}/src/git/*", f"{CORE}/src/worktree/*", f"{CORE}/src/model/*"], "git", "01 07 08 09", ""),
    ([f"{CORE}/src/usage/*"], "usage", "10", ""),
    ([f"{CORE}/src/update/*"], "app_update", "36", ""),
    ([f"{CORE}/src/ssh_ask/*"], "ssh_ask ssh_connect", "38", ""),
    ([f"{CORE}/src/cli/*", f"{CORE}/src/skill/*"], "cli", "02 11", ""),
    ([f"{CORE}/src/ipc/*", f"{CORE}/src/layout/*", f"{CORE}/src/serving.rs"], "core wsl", "04 06 16 38", ""),
    ([f"{CORE}/src/*"], "core cli", "04 06 16", ""),

    ([f"{APP}/src/*ssh*", f"{APP}/assets/ssh*", f"{APP}/src/vm/server*", f"{APP}/src/ui/server*", f"{APP}/src/ui/root/server*"],
     "ssh_scripts ssh_connect ssh_remove ssh_core", "38 40 41", "= ask server_files server_state hostile_server"),
    ([f"{APP}/src/wsl*", f"{APP}/src/vm/deploy.rs"], "wsl app", "30", "conn env_switch env_snapshot"),
    ([f"{APP}/src/conn/*"], "app INT-13 ssh_connect", "03 30 38 40", "= conn state two_apps env_switch app_asks"),
    ([f"{APP}/src/tray_sys/*", f"{APP}/src/notify_sys/*", f"{APP}/src/vm/tray*", f"{APP}/src/vm/toast.rs", f"{APP}/src/vm/attention*"],
     "app", "15 16", "tray tray_login agents"),
    ([f"{APP}/src/*update*", f"{APP}/src/vm/upgrade.rs"], "app_update", "36 06", "update update_first state_update"),
    ([f"{APP}/src/*usage*"], "", "10", "="),
    ([f"{APP}/src/*error*"], "app_errors", "35", "="),
    ([f"{APP}/src/vm/config*"], "single_instance", "31", "= settings servers programs"),
    ([f"{APP}/src/*tabs*", f"{APP}/src/*app_asks*"], "single_instance", "18 31", "= tabs app_asks"),
    ([f"{APP}/src/*quit_stop*", f"{APP}/src/*close*", f"{APP}/src/*session*"], "single_instance int_env_close", "16 18 31", "="),
    ([f"{APP}/src/ui/*", f"{APP}/src/vm/*"], "single_instance", "18 31", "="),
    ([f"{APP}/src/*"], "app", "03 31", "root_wiring smoke"),
    (["assets/*", "docs/ui/*"], "", "", "*"),
    # Tests are chosen by themselves (changed_targets); these hold none.
    ([f"{KIT}/tests/*", f"{APP}/tests/*", f"{CORE}/tests/*", "docs/*", "changes/*", "site/*", "ci/*", ".github/*", ".agents/*",
      ".claude/*", ".githooks/*", "licenses/*", "*.md", "*.hbs", "about.toml", "deny.toml", "justfile"], "", "", ""),
]
DEFAULT = ("core cli", "03 04 31", "")

# Walks over the whole window that a new control or dialog has to pass: they run with every UI change (alpha 6's reviews
# found the lost focus, and what a narrow window cuts, by hand).
UI_WALKS = ["a11y", "key_focus", "lost_focus", "narrow", "press"]
# A file named otherwise than the module that tests it.
UI_ALIAS = {
    "edit": "edit_modal", "text_edit": "text_input", "terminal_view": "term", "terminal_input": "term", "grid_paint": "grid",
    "grid_ops": "grid", "keymap": "key", "keyboard": "key", "sections": "tree", "groups": "tree", "metrics": "tok", "theme": "tok",
    "icons": "tok", "scroll_step": "scroll", "new_worktree": "wt", "remove": "wt", "saver": "layout", "window": "layout",
    "titlebar": "layout", "env_look": "env_edit", "picture": "env_edit", "links": "term", "session": "term_view",
    "session_updates": "update_first", "status": "stat", "autostart": "tray_login",
}

# Code that compiles for one platform or talks to it: natively on Windows too, once per merge.
WINDOWS = [
    "*windows*", "*/win_*", "*/wsl*", "*conpty*", "*/tray_sys/*", "*/notify_sys/*", "*/dozen.rs", f"{CORE}/src/ipc/platform/*",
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


def rule(path: str) -> tuple:
    return next((r[1:] for r in RULES if hit(r[0], path)), DEFAULT)


def suites() -> set:
    """Every suite and target the rules name (`just test-policy` checks that they exist)."""
    return {name for r in RULES for name in r[1].split()} | set(DEFAULT[0].split())


def ui_modules() -> list:
    found = re.findall(r"^mod (\w+);", (ROOT / APP / "tests/ui/main.rs").read_text(encoding="utf-8"), re.M)
    return [m for m in found if m != "harness"]


def ui_named(path: str, modules: list) -> list:
    """The UI modules named like the file or a directory above it: `ui/tabs/strip.rs` → tabs, `vm/server_dialog.rs` → servers."""
    parts = [p.removesuffix("_tests") for p in path.removesuffix(".rs").split("/src/")[-1].split("/")[1:]]
    found = []
    for part in parts:
        part = UI_ALIAS.get(part, part)
        if part in ("root", "mod", "tests"):
            continue
        stem = part.split("_")[0].removesuffix("s")
        found += [m for m in modules if m == part or m.startswith(part) or m.split("_")[0].removesuffix("s") == stem]
    return found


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


def select(files: list, modules: list, targets: list, read) -> dict:
    """{"int": names, "e2e": journey numbers, "ui": modules or ["*"], "windows": bool} for the changed files."""
    suites, journeys, ui = set(), set(), set()
    for f in files:
        ints, e2e, views = rule(f)
        suites |= set(ints.split())
        journeys |= set(e2e.split())
        for view in views.split():
            ui |= set(ui_named(f, modules) or ["root_wiring"]) if view == "=" else {view}
        if m := re.match(rf"{KIT}/tests/journeys/e2e_(\d+)", f):
            journeys.add(m.group(1))
        elif f.startswith(f"{KIT}/tests/journeys/"):
            journeys |= {"01", "18", "31"}
        if m := re.match(rf"{APP}/tests/ui/(\w+)", f):
            ui |= {m.group(1)} if m.group(1) in modules else {"*"}
    for name in changed_targets(files, targets, read):
        if name.startswith("e2e_"):
            journeys |= set() if journeys else {"01", "03", "04"}
        elif name != "ui" and not name.startswith("fast_"):
            suites.add(name)
    if ui:
        ui = {"*"} if "*" in ui else {m for m in ui | set(UI_WALKS) if m in modules}
    return {"int": sorted(suites), "e2e": sorted(journeys), "ui": sorted(ui), "windows": any(hit(WINDOWS, f) for f in files)}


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
        out |= {"code": True, "windows": got["windows"], "ui": bool(got["ui"]), "int": " ".join(got["int"]) or "none",
                "e2e": " ".join(f"E2E-{n}" for n in got["e2e"]) or "none"}
    return {k: v if isinstance(v, str) else str(v).lower() for k, v in out.items()}


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def read_source(path: str) -> str:
    return (ROOT / path).read_text(encoding="utf-8")


def chosen_here(files: list) -> dict:
    return select(files, ui_modules(), test_targets(), read_source)


def plan(base: str | None) -> int:
    if base is None:
        found = subprocess.run(["git", "merge-base", "HEAD", "origin/main"], cwd=ROOT, capture_output=True, text=True)
        base = found.stdout.strip() or "HEAD"
    # `--no-renames` lists both sides of a move.
    files = sorted(set((git("diff", "--no-renames", "--name-only", base) + git("ls-files", "--others", "--exclude-standard")).split("\n")) - {""})
    got = chosen_here(files)
    code = any(f.startswith("crates/") for f in files)
    crates = sorted({f.split("/")[1] for f in files if f.startswith("crates/")})
    print(f"files={len(files)}")
    print(f"unit='{' | '.join(f'rdeps(={c})' for c in crates)}'")
    print(f"int='{' '.join(got['int'])}'")
    print(f"e2e='{' '.join(got['e2e'])}'")
    print(f"ui='{' '.join('all' if m == '*' else m for m in got['ui'])}'")
    print(f"windows={int(got['windows'] and code)}")
    return 0


def selftest() -> int:
    bad = []

    def check(cond: bool, what: str) -> None:
        if not cond:
            bad.append(what)

    targets = [("crates/zookeepr/tests/durability.rs", CORE, "durability"), ("crates/zookeepr/tests/upgrade.rs", CORE, "upgrade"),
               ("crates/zookeepr-app/tests/package.rs", APP, "ssh_package"), ("crates/zookeepr-app/tests/ui/main.rs", APP, "ui"),
               ("crates/zookeepr-testkit/tests/e2e_journeys.rs", KIT, "e2e_journeys")]
    sources = {"crates/zookeepr/tests/durability.rs": "mod cli_home;\n"}
    modules = ["a11y", "key_focus", "lost_focus", "narrow", "press", "tabs", "servers", "server_state", "settings", "root_wiring", "tray"]
    pick = lambda *files: select(list(files), modules, targets, lambda p: sources.get(p, ""))  # noqa: E731

    got = pick(f"{APP}/src/ui/tabs/strip.rs")
    check(got["ui"] == sorted(["tabs", *UI_WALKS]) and "31" in got["e2e"] and not got["windows"], f"a view: {got}")
    check({"servers", "server_state"} <= set(pick(f"{APP}/src/vm/server_dialog.rs")["ui"]), "a file named like its module")
    check("root_wiring" in pick(f"{APP}/src/vm/unheard_of.rs")["ui"], "a view model no module is named after")
    check(pick("docs/ui/ui-spec.toml")["ui"] == ["*"], "the spec is the whole UI suite")
    check(pick("docs/PLAN.md") == {"int": [], "e2e": [], "ui": [], "windows": False}, "a document needs nothing")
    check(pick("new/place.rs")["int"] == sorted(DEFAULT[0].split()), "an unknown place")
    check(pick(f"{CORE}/src/pty/windows.rs")["windows"] and not pick(f"{CORE}/src/pty/unix.rs")["windows"], "platform code")
    check(pick(f"{CORE}/tests/durability.rs")["int"] == ["durability"], "a changed test runs itself")
    check(pick(f"{CORE}/tests/cli_home/mod.rs")["int"] == ["durability"], "a shared helper runs the targets that declare it")
    check(pick(f"{APP}/tests/package.rs")["int"] == ["ssh_package"], "a target named otherwise than its file")
    check(pick(f"{KIT}/tests/journeys/e2e_38_server.rs")["e2e"] == ["38"], "a changed journey runs itself")
    check(pick(f"{APP}/tests/ui/tray.rs")["ui"] == sorted(["tray", *UI_WALKS]), "a changed UI module")
    check(pick(f"{APP}/tests/ui/harness/mod.rs")["ui"] == ["*"], "the UI harness")

    def outputs(files, event="pull_request", draft=False, quarantined=False):
        return ci_outputs(files, event, draft, quarantined, lambda f: pick(*f))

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
    draft = outputs([f"{CORE}/src/git/status.rs"], draft=True)
    check(draft == {"code": "true", "full": "false", "windows": "false", "wsl": "false", "ui": "false", "mutants": "false",
                    "int": "git", "e2e": "E2E-01 E2E-07 E2E-08 E2E-09"}, f"a draft: {draft}")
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

    # What alpha 6's reviews found by running the programs (docs/research/dev-speed.md) has tests now: a change to the code
    # each finding was in chooses them.
    findings = [
        (f"{APP}/src/ui/root/render.rs", "ui", "key_focus"),          # keys typed into a button after its menu closed
        (f"{APP}/src/ui/root/servers.rs", "ui", "lost_focus"),        # keys went nowhere after "Try again"
        (f"{APP}/src/ui/settings.rs", "ui", "narrow"),                # a control cut in a narrow window
        (f"{APP}/src/vm/tabs.rs", "ui", "app_asks"),                  # `terminal move` not shown in the open window
        (f"{CORE}/src/update/mod.rs", "int", "app_update"),           # an open older app called a renamed command
        (f"{APP}/assets/ssh-remove.sh", "int", "ssh_scripts"),        # a linked folder left behind, a script cut short
        (f"{APP}/assets/ssh-remove.sh", "e2e", "41"),                 # removed on one computer, installed again by another
        (f"{CORE}/src/term/owner.rs", "e2e", "41"),                   # a tab two computers show was live on one
        (f"{APP}/src/vm/server_remove.rs", "e2e", "38"),              # "will go on" for programs that end
        (f"{APP}/src/conn/env.rs", "e2e", "40"),                      # a changed address called "the same server"
        (f"{CORE}/src/ipc/launch/policy.rs", "int", "core"),          # a full disk at the start not named
    ]
    for f, kind, want in findings:
        got = chosen_here([f])[kind]
        check(want in got, f"a change to {f} chooses {kind} {got}, without {want}")

    # RULES against the tree: a pattern that matches nothing protects nothing.
    tracked = git("ls-files", "--cached", "--others", "--exclude-standard").split("\n")
    for globs in [r[0] for r in RULES] + [FULL, WINDOWS, WSL]:
        for g in globs:
            check(any(fnmatch.fnmatchcase(f, g) for f in tracked), f"`{g}` matches no file")
    known = set(ui_modules())
    named = {m for r in RULES for m in r[3].split()} - {"=", "*"} | set(UI_WALKS) | set(UI_ALIAS.values())
    check(named <= known, f"no UI module is called {sorted(named - known)}")
    numbers = {m.group(1) for f in tracked if (m := re.match(rf"{KIT}/tests/journeys/e2e_(\d+)", f))}
    journeys = {n for r in RULES for n in r[2].split()} | set(DEFAULT[1].split())
    check(journeys <= numbers, f"no journey is called {sorted(journeys - numbers)}")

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
