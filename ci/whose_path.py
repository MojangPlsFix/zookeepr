"""Rule `whose-path` of ci/test-policy.py: a path of a repository is looked at through `files::here` alone.

Windows asks another computer for a file by its path, and signs the user in there. A link in a repository can lead to one,
so whoever wrote the repository would learn who opened it. `files::here` follows every link by its text first."""
import re
from pathlib import Path

CORE = "crates/zookeepr/src/"
HELPER = CORE + "files/here.rs"
# Whose paths the other files of the core look at: never one that a repository names or holds. A file that is in no line
# here gives a reason at each look, `// whose-path: <reason>`.
WHOSE = {
    "zookeepr's own folders and files": (
        "agent/relaunch_sys.rs", "cli/errors.rs", "env/command.rs", "env/shell_integration.rs", "errors/",
        "ipc/client.rs", "ipc/holder/", "ipc/launch.rs", "ipc/launch/", "ipc/platform/", "ipc/server.rs", "layout/sys.rs",
        "log.rs", "serving.rs", "ssh_ask/sys.rs", "store/sys.rs", "term/files.rs",
        "term/registry_program.rs", "term/registry_typed.rs", "update/sys.rs", "usage/fixture_sys.rs",
        "usage/reporter_sys.rs"),
    "the system's": ("agent/own_sys.rs", "agent/sys.rs", "env/sys.rs", "ipc/ending.rs", "pty/linux.rs", "pty/linux_jobs.rs", "pty/mod.rs",
                     "pty/unix.rs"),
    "the programs of the user and their files in his home": (
        "agent/hooks/sys.rs", "agent/setup/sys.rs", "agent/update/sys.rs", "ipc/resumer/returns.rs", "pty/windows.rs",
        "usage/copilot_sys.rs", "usage/cred_fs_sys.rs", "usage/creds_sys.rs"),
    "folders the user chose or a program of his stood in": (
        "clone/sys.rs", "ipc/clones.rs", "ipc/resumer/reopen.rs", "ipc/resumer/restart.rs", "ipc/resumer/world.rs",
        "ipc/server/git.rs", "ipc/server/git/worktree.rs", "model/service.rs", "term/registry.rs"),
    "folders the user types, and no link in them": ("ipc/fs_list.rs",),
    "of tests": ("agent/scratch.rs",),
}
LOOKS = re.compile(
    r"\bfs::(?!Metadata\b|DirEntry\b|Permissions\b|self\b)[a-z]\w+\s*\(|\bFile::(?:open|create|options)\w*\(|\bOpenOptions::new\("
    r"|\bcanonicalize\(|\.(?:read_link|read_dir|symlink_metadata|exists|try_exists)\(\)"
    r"|\bPath::(?:is_file|is_dir|exists)\b|\bPath::new\([^;\n]*\)\.is_(?:file|dir)\(\)"
    # A path put together by hand is about to be looked at.
    r"|\bPath::new\([^;\n]*\broot\b[^;\n]*\)\.join\(")


def check(root: Path, files: list[Path], tools) -> list[str]:
    """`tools` is ci/test-policy.py: how it reads Rust and its exemptions."""
    listed = {CORE + name: 0 for names in WHOSE.values() for name in names}
    problems = []
    for path in files:
        rel = path.relative_to(root)
        name = rel.as_posix()
        if not name.startswith(CORE) or name == HELPER or tools["is_test_file"](rel):
            continue
        if not LOOKS.search(path.read_text(encoding="utf-8")):
            continue
        _, masked, tests = tools["test_code"](root, path)
        found = sorted({masked.count("\n", 0, m.start()) for m in LOOKS.finditer(masked)
                        if not any(start <= m.start() < end for start, end in tests)})
        owner = next((entry for entry in listed if name == entry or entry.endswith("/") and name.startswith(entry)), None)
        if owner:
            listed[owner] += len(found)
            continue
        lines = path.read_text(encoding="utf-8").splitlines()
        problems += [
            f"whose-path: {name}:{i + 1}: looks at the disk by itself: a path of a repository goes through `files::here`, "
            "or Windows signs the user in to the computer a link names; for another path say whose it is in "
            "`// whose-path: <reason>`, or for the whole file in ci/whose_path.py"
            for i in found if not tools["exempt"](lines, i, "whose-path")
        ]
    return problems + [f"whose-path: ci/whose_path.py: {entry} looks at nothing: take it out"
                       for entry, count in listed.items() if not count]
