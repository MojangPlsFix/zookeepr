#!/usr/bin/env python3
"""`just licenses-check` (ROADMAP M0.B7; D19, D28): licence texts and hashes present and matching.

Rules (docs/acceptance/usage-build.md):
  project-license   AC-LIC-01  LICENSE is the Apache-2.0 text (whitespace-normalised, equal to the apache.org text) and
                               `cargo metadata` shows `license = "Apache-2.0"` for every workspace crate
  licenses-folder   AC-LIC-05  licenses/SHA256SUMS lists exactly the licence texts in licenses/, each non-empty and with
                               its recorded hash; the libghostty-vt and ConPTY texts are among them; THIRD-PARTY-NOTICES
                               names every one as `licenses/<path>`
  font-hashes       AC-LIC-06, AC-LIC-07  licenses/fonts.toml records every file in assets/fonts/ (and nothing else), each
                               file's SHA-256 equals the record (the subset hash for a subset build) and assets/fonts/SHA256SUMS
                               agrees; every font names licence texts listed in SHA256SUMS; the Symbols Nerd Font record is
                               version >= 3.5.1, cleared, and its glyph sets (each with a licence and texts named in its
                               NOTICE.md) add up to the recorded codepoint count
  allowlist-sync    D19        about.toml `accepted` equals deny.toml `[licenses].allow`
  herdr-headers     AC-LIC-08  the .rs files under crates/ whose header says `Derived from herdr-<app|core>` are exactly the
                               "Herdr-derived files" list of THIRD-PARTY-NOTICES (about.hbs)
  nested-texts      AC-LIC-05  a licence or notice file that a crate of THIRD-PARTY-NOTICES ships beside its own licence, and
                               a <copyright> block of an XML file there that is not MIT's, is in THIRD-PARTY-NOTICES or
                               licenses/, or listed in ci/licence-files-skipped.txt with why not
  zig-deps          AC-LIC-05  every package of deps/libghostty-vt.txt (in the fetched libghostty-vt source, when present)
                               has a licence text in licenses/libghostty-vt-deps/
M4.O1 adds the Orca rule, notices-cover-tree stays with its own task.
"""

import fnmatch
import hashlib
import html
import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LICENSES = ROOT / "licenses"
FONTS = ROOT / "assets/fonts"
NOTICES = ROOT / "THIRD-PARTY-NOTICES"
# SHA-256 of https://www.apache.org/licenses/LICENSE-2.0.txt with every whitespace run collapsed to one space.
APACHE_2_0_NORMALISED_SHA256 = "0ffddef9e48f8a09aed5caf2d44f7ba1c1be2d9b8e0a6f693b1635b2d5566645"
# Texts that are not fonts' (the fonts' come from fonts.toml): libghostty-vt MIT, ConPTY MIT + NOTICE, AWS-LC.
REQUIRED_TEXTS = ("libghostty-vt-MIT.txt", "ConPTY-MIT.txt", "ConPTY-NOTICE.md", "AWS-LC-LICENSE.txt")
# Files in licenses/ that are not licence texts.
NOT_TEXTS = {"README.md", "SHA256SUMS", "fonts.toml"}
NERD_FONT_MIN = (3, 5, 1)
# What a crate ships a licence or notice under; its own at its top (LICENSE, LICENSE-MIT, COPYING, …) is cargo-about's.
LICENCE_NAME = re.compile(r"licen[sc]e|copying|notice|copyright", re.I)
OWN_LICENCE = re.compile(
    r"^(un)?(licen[sc]e|copying|notice|copyright)([-_.](apache|mit|bsd|zlib|isc|boost|unicode|cc0|0bsd|2\.0|md|txt|markdown)[\w.-]*)?$",
    re.I,
)
SKIPPED = "ci/licence-files-skipped.txt"
# A protocol's copyright block with this grant is MIT, the licence its crate is listed under.
MIT_GRANT = "Permission is hereby granted, free of charge"

errors: list[str] = []


def err(rule: str, msg: str) -> None:
    errors.append(f"licenses-check [{rule}]: {msg}")


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_sums(path: Path, rule: str) -> dict[str, str]:
    sums: dict[str, str] = {}
    for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        m = re.fullmatch(r"([0-9a-f]{64}) [ *](\S.*)", line)
        if not m:
            err(rule, f"{path.relative_to(ROOT)}:{n}: not a `<sha256>  <path>` line")
        elif m[2] in sums:
            err(rule, f"{path.relative_to(ROOT)}:{n}: {m[2]} is listed twice")
        else:
            sums[m[2]] = m[1]
    return sums


def check_project_license() -> None:
    rule = "project-license"
    text = (ROOT / "LICENSE").read_text(encoding="utf-8")
    if hashlib.sha256(" ".join(text.split()).encode()).hexdigest() != APACHE_2_0_NORMALISED_SHA256:
        err(rule, "LICENSE is not the Apache-2.0 text (https://www.apache.org/licenses/LICENSE-2.0.txt)")
    out = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        cwd=ROOT, check=True, capture_output=True, text=True,
    ).stdout
    packages = json.loads(out)["packages"]
    if not packages:
        err(rule, "cargo metadata lists no workspace crate")
    for pkg in packages:
        if pkg.get("license") != "Apache-2.0":
            err(rule, f"crate `{pkg['name']}` has license {pkg.get('license')!r}, expected \"Apache-2.0\"")


def check_licenses_folder() -> dict[str, str]:
    rule = "licenses-folder"
    sums = read_sums(LICENSES / "SHA256SUMS", rule)
    present = {p.relative_to(LICENSES).as_posix() for p in LICENSES.rglob("*") if p.is_file()} - NOT_TEXTS
    for rel in sorted(present - sums.keys()):
        err(rule, f"licenses/{rel} is not listed in licenses/SHA256SUMS")
    for rel in sorted(sums.keys() - present):
        err(rule, f"licenses/SHA256SUMS lists licenses/{rel}, which is missing")
    for rel in REQUIRED_TEXTS:
        if rel not in sums:
            err(rule, f"licenses/{rel} is required (AC-LIC-05) but not listed in licenses/SHA256SUMS")
    notices = NOTICES.read_text(encoding="utf-8")
    for rel, want in sorted(sums.items()):
        path = LICENSES / rel
        if not path.is_file():
            continue
        if path.stat().st_size == 0:
            err(rule, f"licenses/{rel} is empty")
        got = sha256(path)
        if got != want:
            err(rule, f"licenses/{rel}: sha256 {got}, recorded {want} (licence texts are verbatim upstream copies)")
        if f"licenses/{rel}" not in notices:
            err(rule, f"THIRD-PARTY-NOTICES does not name licenses/{rel} (about.hbs, then `just notices`)")
    return sums


def version_tuple(version: str) -> tuple[int, ...]:
    m = re.match(r"(\d+)\.(\d+)\.(\d+)", version)
    return tuple(int(x) for x in m.groups()) if m else ()


def nested_texts(crate: Path) -> list[tuple[str, str]]:
    """What `crate` ships beside its own licence, each as its path in the crate and the text: licence files, and the
    copyright blocks of protocol descriptions (XML) that are not MIT's."""
    found = []
    for folder, _, files in os.walk(crate):
        top = Path(folder) == crate
        for name in files:
            path = (Path(folder) / name).relative_to(crate).as_posix()
            if LICENCE_NAME.search(name) and not name.endswith((".rs", ".a")) and not (top and OWN_LICENCE.match(name)):
                found.append((path, (crate / path).read_text(encoding="utf-8", errors="replace")))
            elif name.endswith(".xml"):
                xml = (crate / path).read_text(encoding="utf-8", errors="replace")
                for block in re.findall(r"<copyright>(.*?)</copyright>", xml, re.S):
                    text = html.unescape(block.replace("<![CDATA[", "").replace("]]>", ""))
                    if MIT_GRANT not in " ".join(text.split()):
                        found.append((path, text))
    return sorted(found)


def check_nested_texts(sums: dict[str, str]) -> None:
    rule = "nested-texts"
    listed = re.findall(r"^- (\S+) (\d\S*)", NOTICES.read_text(encoding="utf-8"), re.M)
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8",
    ).stdout
    sources = {
        (p["name"], p["version"]): Path(p["manifest_path"]).parent
        for p in json.loads(out)["packages"] if p["source"]
    }
    lines = (ROOT / SKIPPED).read_text(encoding="utf-8").splitlines()
    skipped = [line.split()[0] for line in lines if line and not line.startswith("#")]
    used = set()
    # Where a text may already be: the notices, which cargo-about fills with most, and the copies in licenses/.
    ours = [html.unescape(NOTICES.read_text(encoding="utf-8"))]
    ours += [(LICENSES / rel).read_text(encoding="utf-8") for rel in sums if (LICENSES / rel).is_file()]
    ours = [" ".join(text.split()) for text in ours]
    for name, version in sorted(set(listed) & sources.keys()):
        crate = sources[name, version]
        for path, text in nested_texts(crate):
            key = f"{name}/{path}"
            matches = [p for p in skipped if fnmatch.fnmatchcase(key, p)]
            used.update(matches)
            if matches:
                continue
            text = " ".join(text.split())
            if not any(text in one for one in ours):
                err(rule, f"{name} {version} ships {path}: copy it to licenses/ and name it in about.hbs, "
                          f"or list it in {SKIPPED} with why it needs none")
    for pattern in sorted(set(skipped) - used):
        err(rule, f"{SKIPPED}: {pattern} matches no file of a shipped crate")


def check_fonts(sums: dict[str, str]) -> None:
    rule = "font-hashes"
    fonts = tomllib.loads((LICENSES / "fonts.toml").read_text(encoding="utf-8")).get("font", [])
    shipped = {p.name for p in FONTS.iterdir() if p.is_file() and p.name != "SHA256SUMS"}
    recorded = [f.get("file") for f in fonts]
    for name in sorted(shipped - set(recorded)):
        err(rule, f"assets/fonts/{name} has no [[font]] record in licenses/fonts.toml")
    for name in sorted({n for n in recorded if recorded.count(n) > 1}):
        err(rule, f"licenses/fonts.toml records {name} more than once")
    font_sums = read_sums(FONTS / "SHA256SUMS", rule)
    for font in fonts:
        name = font.get("file")
        missing = [k for k in ("file", "family", "version", "archive", "archive_sha256", "member", "sha256", "license", "texts") if not font.get(k)]
        if missing:
            err(rule, f"licenses/fonts.toml [[font]] {name!r} lacks {', '.join(missing)}")
            continue
        path = FONTS / name
        if not path.is_file():
            err(rule, f"licenses/fonts.toml records assets/fonts/{name}, which is missing")
            continue
        if "subset_sha256" in font and not font.get("subset_recipe"):
            err(rule, f"{name}: a subset build needs its `subset_recipe`")
        want = font.get("subset_sha256", font["sha256"])
        got = sha256(path)
        if got != want:
            err(rule, f"assets/fonts/{name}: sha256 {got}, recorded {want} in licenses/fonts.toml (fonts ship unmodified, D28)")
        if font_sums.get(name) != want:
            err(rule, f"assets/fonts/SHA256SUMS has {font_sums.get(name)} for {name}, licenses/fonts.toml {want}")
        texts = list(font["texts"]) + [t for s in font.get("set", []) for t in s.get("texts", [])]
        for text in texts:
            if text not in sums:
                err(rule, f"{name}: licence text licenses/{text} is not listed in licenses/SHA256SUMS")
        if font["license"] == "aggregate":
            check_aggregate(rule, font)
    for name in sorted(font_sums.keys() - set(recorded)):
        err(rule, f"assets/fonts/SHA256SUMS lists {name}, which licenses/fonts.toml does not record")


def check_aggregate(rule: str, font: dict) -> None:
    """The Symbols Nerd Font clearance record (AC-LIC-07)."""
    name = font["file"]
    if version_tuple(font["version"]) < NERD_FONT_MIN:
        err(rule, f"{name}: version {font['version']} is older than {'.'.join(map(str, NERD_FONT_MIN))}")
    if font.get("clearance") != "cleared":
        err(rule, f"{name}: clearance is {font.get('clearance')!r}; an uncleared aggregate cannot ship (AC-LIC-07)")
    sets = font.get("set", [])
    if not sets:
        err(rule, f"{name}: an aggregate font needs its [[font.set]] records")
    notice = LICENSES / font["texts"][0]
    notice_text = notice.read_text(encoding="utf-8") if notice.is_file() else ""
    for s in sets:
        if not (s.get("name") and s.get("codepoints") and s.get("license") and s.get("texts") and s.get("glyphs")):
            err(rule, f"{name}: set {s.get('name')!r} needs name, codepoints, glyphs, license and texts")
            continue
        for text in s["texts"]:
            if f"`{Path(text).name}`" not in notice_text:
                err(rule, f"{name}: set {s['name']!r}: {notice.relative_to(ROOT)} does not name `{Path(text).name}`")
    total = sum(int(s.get("glyphs", 0)) for s in sets)
    if total != font.get("codepoints"):
        err(rule, f"{name}: the sets cover {total} codepoints, the record says {font.get('codepoints')}")


def check_allowlist_sync() -> None:
    rule = "allowlist-sync"
    about = set(tomllib.loads((ROOT / "about.toml").read_text(encoding="utf-8")).get("accepted", []))
    deny = set(tomllib.loads((ROOT / "deny.toml").read_text(encoding="utf-8")).get("licenses", {}).get("allow", []))
    for lic in sorted(about - deny):
        err(rule, f"about.toml accepts {lic}, deny.toml [licenses].allow does not")
    for lic in sorted(deny - about):
        err(rule, f"deny.toml [licenses].allow has {lic}, about.toml `accepted` does not")


def check_herdr_headers() -> None:
    rule = "herdr-headers"
    header = re.compile(r"Derived from herdr-(app|core) ")
    found = {
        p.relative_to(ROOT).as_posix()
        for p in (ROOT / "crates").rglob("*.rs")
        if header.search(p.read_text(encoding="utf-8"))
    }
    text = NOTICES.read_text(encoding="utf-8")
    m = re.search(r"^Herdr-derived files:\n((?:- \S+\n)+)", text, re.M)
    listed = {line[2:] for line in m[1].splitlines()} if m else set()
    if not m:
        err(rule, "THIRD-PARTY-NOTICES has no `Herdr-derived files:` list (about.hbs, then `just notices`)")
    for rel in sorted(found - listed):
        err(rule, f"{rel} has a Herdr header but is not in THIRD-PARTY-NOTICES's Herdr-derived files list")
    for rel in sorted(listed - found):
        err(rule, f"THIRD-PARTY-NOTICES lists {rel} as Herdr-derived, but it has no `Derived from herdr-` header")


def check_zig_deps() -> None:
    rule = "zig-deps"
    lists = sorted((ROOT / "third_party").glob("libghostty-vt-*/deps/libghostty-vt.txt"))
    if not lists:
        return  # `just fetch` has not run; CI jobs that fetch run this check for real
    folder = {p.name for p in (LICENSES / "libghostty-vt-deps").iterdir()}
    for path in lists:
        for url in path.read_text(encoding="utf-8").split():
            name = url.rsplit("/", 1)[-1].split("-", 1)[0]
            if not any(f.startswith(f"{name}-") for f in folder):
                err(rule, f"{path.relative_to(ROOT)} lists `{name}`: no licences/libghostty-vt-deps/{name}-* text")


def main() -> int:
    check_project_license()
    sums = check_licenses_folder()
    check_fonts(sums)
    check_allowlist_sync()
    check_herdr_headers()
    check_zig_deps()
    check_nested_texts(sums)
    for e in errors:
        print(e, file=sys.stderr)
    if errors:
        return 1
    print("licenses-check: ok (project-license, licenses-folder, font-hashes, allowlist-sync, herdr-headers, zig-deps, nested-texts)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
