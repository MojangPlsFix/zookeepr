#!/usr/bin/env python3
"""Release archive manifests (M5.B1; AC-PKG-01, AC-PKG-04): the archive holds exactly the documented entries.

  ci/dist-manifest.py <archive>             check a zookeepr-<ver>-{linux-x86_64.tar.gz,windows-x86_64.zip}
  ci/dist-manifest.py --expect linux|windows  print the expected entries (one per line)

Entries are relative to the archive's single top-level folder `zookeepr-<ver>-<platform>/`. `licenses/…` is every file
of the repository's licenses/. The Linux binaries must be mode 0755 (AC-PKG-04), and the `zookeepr` for
distros and servers static (AC-SSH-72). Python 3.10 (the CI image's).
"""
import re
import struct
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HICOLOR_SIZES = (16, 24, 32, 48, 64, 128, 256)  # ui-spec.toml metrics.logo.hicolor_sizes
WINDOWS_ICONS = ("zookeepr.ico", "tray-dark.png", "tray-light.png", "zookeepr-toast.png")  # metrics.logo.windows_zip_icons
NAME = re.compile(r"^zookeepr-(?P<ver>\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)-(?P<plat>linux-x86_64\.tar\.gz|windows-x86_64\.zip)$")
EXECUTABLES = ("bin/zookeepr-app", "bin/zookeepr")


def notices() -> list[str]:
    files = ["LICENSE", "THIRD-PARTY-NOTICES"]
    files += sorted(p.relative_to(ROOT).as_posix() for p in (ROOT / "licenses").rglob("*") if p.is_file())
    return files


def expected(platform: str) -> list[str]:
    if platform == "linux":
        entries = [*EXECUTABLES, "share/applications/zookeepr.desktop", "install.sh"]
        entries += [f"share/icons/hicolor/{n}x{n}/apps/zookeepr.png" for n in HICOLOR_SIZES]
        entries.append("share/icons/hicolor/scalable/apps/zookeepr.svg")
    else:
        entries = ["zookeepr-app.exe", "zookeepr.exe", "ghostty-vt.dll", "conpty/conpty.dll",
                   "conpty/x64/OpenConsole.exe", "linux/zookeepr", "install.ps1"]
        entries += [f"icons/{name}" for name in WINDOWS_ICONS]
    return sorted(entries + notices())


def members(archive: Path) -> dict[str, int | None]:
    """File entries → Unix mode (None in a zip), directories left out."""
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as z:
            return {i.filename: None for i in z.infolist() if not i.is_dir()}
    with tarfile.open(archive) as t:
        out = {}
        for m in t.getmembers():
            if m.isdir():
                continue
            if not m.isfile():
                raise SystemExit(f"dist-manifest: {archive.name}: {m.name} is not a regular file")
            out[m.name] = m.mode & 0o7777
        return out


def read(archive: Path, name: str) -> bytes:
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as z:
            return z.read(name)
    with tarfile.open(archive) as t:
        return t.extractfile(name).read()


def static(elf: bytes) -> bool:
    """Whether a 64-bit little-endian ELF program names no loader (PT_INTERP): it runs on any Linux."""
    if elf[:6] != b"\x7fELF\x02\x01":
        return False
    table, = struct.unpack_from("<Q", elf, 32)
    size, count = struct.unpack_from("<HH", elf, 54)
    return all(struct.unpack_from("<I", elf, table + i * size)[0] != 3 for i in range(count))


def check(archive: Path) -> int:
    m = NAME.match(archive.name)
    if not m:
        print(f"dist-manifest: {archive.name} is not zookeepr-<ver>-linux-x86_64.tar.gz or zookeepr-<ver>-windows-x86_64.zip", file=sys.stderr)
        return 1
    platform = "linux" if m["plat"].startswith("linux") else "windows"
    top = f"zookeepr-{m['ver']}-{m['plat'].split('.')[0]}/"
    problems = []
    found = {}
    for name, mode in members(archive).items():
        if "\\" in name:
            problems.append(f"entry {name!r} uses a backslash separator")
        if not name.startswith(top):
            problems.append(f"entry {name!r} is outside the top-level folder {top}")
            continue
        found[name[len(top):]] = mode
    want = expected(platform)
    for name in sorted(set(want) - set(found)):
        problems.append(f"missing {name}")
    for name in sorted(set(found) - set(want)):
        problems.append(f"unexpected {name}")
    if platform == "linux":
        for name in EXECUTABLES:
            if name in found and found[name] != 0o755:
                problems.append(f"{name} has mode {found[name]:04o}, not 0755")
    # What the app puts into distros and on servers.
    core = "bin/zookeepr" if platform == "linux" else "linux/zookeepr"
    if core in found and not static(read(archive, top + core)):
        problems.append(f"{core} is no static Linux program")
    for p in problems:
        print(f"dist-manifest: {archive.name}: {p}", file=sys.stderr)
    if problems:
        return 1
    print(f"dist-manifest: {archive.name}: ok ({len(want)} entries under {top})")
    return 0


def main(argv: list[str]) -> int:
    if len(argv) == 2 and argv[0] == "--expect" and argv[1] in ("linux", "windows"):
        print("\n".join(expected(argv[1])))
        return 0
    if len(argv) == 1 and not argv[0].startswith("-"):
        return check(Path(argv[0]))
    print("usage: ci/dist-manifest.py <archive> | --expect linux|windows", file=sys.stderr)
    return 64


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
