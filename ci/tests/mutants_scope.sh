#!/usr/bin/env bash
# AC-BUILD-21: ci/mutants-scope-check.py on the real tree, on the overlay fixtures of ci/mutants-fixtures/scope/ (the
# real .cargo/mutants.toml with an exclusion removed or a logic crate excluded) and on a tiny scratch workspace.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
fx=$root/ci/mutants-fixtures/scope
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_scope: FAIL: $*" >&2; fail=1; }
check_py() { python3 "$root/ci/mutants-scope-check.py" "$@"; }

# expect_fail NAME PATTERN ARGS… : exits non-zero and the output matches PATTERN
expect_fail() {
    local name=$1 pat=$2 out rc
    shift 2
    set +e
    out=$(check_py "$@" 2>&1)
    rc=$?
    set -e
    [[ $rc -ne 0 ]] || { check "$name: passed"; return; }
    grep -qE "$pat" <<<"$out" || check "$name: output does not match /$pat/: $out"
}

# The real tree.
check_py >/dev/null || check "the real tree fails the scope check"

# Overlays on the real config.
overlay() { # FIXTURE OUT
    python3 - "$fx/$1.toml" "$root/.cargo/mutants.toml" "$2" <<'P'
import re, sys, tomllib
ov = tomllib.load(open(sys.argv[1], "rb"))
lines = open(sys.argv[2]).read().splitlines()
for g in ov.get("remove_exclude_globs", []):
    kept = [l for l in lines if not l.strip().startswith(f'"{g}"')]
    assert len(kept) < len(lines), f"{g} is not in the config"
    lines = kept
for g in ov.get("add_exclude_globs", []):
    i = next(i for i, l in enumerate(lines) if re.match(r"\s*exclude_globs\s*=\s*\[", l))
    lines.insert(i + 1, f'  "{g}",  # fixture')
open(sys.argv[3], "w").write("\n".join(lines) + "\n")
P
}
overlay drops-exclusion "$work/drops.toml"
expect_fail drops-exclusion 'crates/ghostty-vt-sys/\*\*: out-of-scope category missing' --config "$work/drops.toml"
overlay excludes-logic "$work/excludes.toml"
expect_fail excludes-logic 'crates/zookeepr-proto/\*\*: exclude_globs entry excludes in-scope logic' --config "$work/excludes.toml"

# A scratch workspace: one in-scope crate (`zookeepr-app`) with a view model and one IO file.
mkfx() { # DIR
    local d=$1
    mkdir -p "$d/ci" "$d/.cargo" "$d/crates/zookeepr-app/src/vm"
    printf '[workspace]\nmembers = ["crates/zookeepr-app"]\nresolver = "2"\n' >"$d/Cargo.toml"
    printf '[package]\nname = "zookeepr-app"\nversion = "0.0.0"\nedition = "2024"\n' >"$d/crates/zookeepr-app/Cargo.toml"
    printf 'pub mod vm;\npub mod io;\n' >"$d/crates/zookeepr-app/src/lib.rs"
    printf 'pub mod tabs;\n' >"$d/crates/zookeepr-app/src/vm/mod.rs"
    printf 'pub fn next(i: usize) -> usize { i + 1 }\n' >"$d/crates/zookeepr-app/src/vm/tabs.rs"
    printf 'pub fn read() -> u8 { 1 }\n' >"$d/crates/zookeepr-app/src/io.rs"
    cat >"$d/.cargo/mutants.toml" <<'T'
examine_globs = [
  "crates/zookeepr-app/src/vm/**/*.rs", # view models
]
exclude_globs = [
  "crates/zookeepr-app/src/io.rs",      # IO shell
  "crates/zookeepr-app/src/lib.rs",     # declarations
  "crates/zookeepr-app/src/vm/mod.rs",  # declarations
]
T
    cat >"$d/ci/mutants-scope.toml" <<'T'
must_include = [
  "crates/zookeepr-app/src/vm/tabs.rs",
]
config_must_exclude = [
  "crates/zookeepr-app/src/io.rs",
]
must_exclude = [
  "crates/zookeepr-app/src/io.rs",
  "crates/zookeepr-app/src/lib.rs",
  "crates/zookeepr-app/src/vm/mod.rs",
]
T
    printf '# comment\ncrates/zookeepr-app/src/vm/**/*.rs\n' >"$d/ci/mutants-critical.txt"
    : >"$d/ci/mutants-weekly.txt"
}
mkfx "$work/ok"
check_py --root "$work/ok" >/dev/null || check "the scratch workspace fails the scope check"

mkfx "$work/gpui"
printf 'use gpui::Div;\npub fn f() {}\n' >"$work/gpui/crates/zookeepr-app/src/vm/tabs.rs"
expect_fail gpui 'vm/tabs.rs:1: a view model imports gpui' --root "$work/gpui"

mkfx "$work/unclassified"
printf 'pub mod vm;\npub mod io;\npub mod fresh;\n' >"$work/unclassified/crates/zookeepr-app/src/lib.rs"
printf 'pub fn g() -> u8 { 2 }\n' >"$work/unclassified/crates/zookeepr-app/src/fresh.rs"
expect_fail unclassified 'fresh.rs: top-level module .* neither must_include nor must_exclude' --root "$work/unclassified"

mkfx "$work/critical"
echo 'crates/zookeepr-app/src/vm/gone.rs' >>"$work/critical/ci/mutants-critical.txt"
echo 'crates/zookeepr-app/src/vm/lost.rs' >>"$work/critical/ci/mutants-weekly.txt"
expect_fail critical 'vm/gone.rs: ci/mutants-critical.txt names no file' --root "$work/critical"
expect_fail critical 'vm/lost.rs: ci/mutants-weekly.txt names no file' --root "$work/critical"

mkfx "$work/dropped"
sed -i 's|^pub mod tabs;|// not declared|' "$work/dropped/crates/zookeepr-app/src/vm/mod.rs"
expect_fail dropped 'tabs.rs: matches must_include but cargo-mutants does not list it' --root "$work/dropped"

mkfx "$work/leaks"
sed -i 's|^  "crates/zookeepr-app/src/lib.rs", .*||; s|^  "crates/zookeepr-app/src/io.rs",      # IO shell|  "crates/zookeepr-app/src/io.rs",      # IO shell|' "$work/leaks/.cargo/mutants.toml"
sed -i 's|"crates/zookeepr-app/src/vm/\*\*/\*.rs", # view models|"crates/zookeepr-app/src/vm/**/*.rs", # view models\n  "crates/zookeepr-app/src/io.rs",      # wrongly examined|; /^exclude_globs/,/^]/{/src\/io.rs/d}' "$work/leaks/.cargo/mutants.toml"
expect_fail leaks 'io.rs: listed by cargo-mutants but matches must_exclude' --root "$work/leaks"

[[ $fail -eq 0 ]] && echo "mutants_scope: ok"
exit "$fail"
