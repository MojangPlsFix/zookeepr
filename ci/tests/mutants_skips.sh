#!/usr/bin/env bash
# AC-BUILD-24: ci/check-mutants-skips.sh on the fixtures in ci/mutants-fixtures/skips/ and on mutants.toml variants.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
fx=$root/ci/mutants-fixtures/skips
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_skips: FAIL: $*" >&2; fail=1; }

# run_tree DIR [--list] -> sets rc and out
run_tree() {
    set +e
    out=$(MUTANTS_SKIPS_ROOT=$1 "$root/ci/check-mutants-skips.sh" "${@:2}" 2>&1)
    rc=$?
    set -e
}
tree_with() { # fixture -> a fresh tree whose only source is that fixture
    local d=$work/$1
    mkdir -p "$d/crates/fx/src"
    cp "$fx/$1" "$d/crates/fx/src/lib.rs"
    echo "$d"
}

for name in bare empty_reason short_reason blank_line_between; do
    d=$(tree_with $name.rs)
    run_tree "$d"
    [[ $rc -ne 0 ]] || check "$name.rs passed"
    # the attribute is on line 1 (bare) or 2 (comment first) or 3 (blank line first)
    grep -qE 'crates/fx/src/lib\.rs:[0-9]+: skip attribute without' <<<"$out" || check "$name.rs: no file:line in: $out"
done
d=$(tree_with bare.rs)
run_tree "$d"
grep -q 'lib.rs:1:' <<<"$out" || check "bare.rs: wrong line in: $out"

for name in ok ok_cfg_attr ok_inner; do
    d=$(tree_with $name.rs)
    run_tree "$d"
    [[ $rc -eq 0 ]] || check "$name.rs failed: $out"
done

# --list prints file:line<TAB>reason for each skip (the report shows them).
d=$(tree_with ok.rs)
run_tree "$d" --list
want=$'crates/fx/src/lib.rs:2\tloops forever when the peer never closes\ncrates/fx/src/lib.rs:6\tthe clamp is a provably equivalent mutant of min'
[[ $out == "$want" ]] || check "--list output differs: $out"

# .cargo/mutants.toml: every exclusion carries a `# reason`.
toml_tree() {
    local d=$work/toml-$1
    mkdir -p "$d/.cargo"
    printf '%s\n' "${@:2}" >"$d/.cargo/mutants.toml"
    echo "$d"
}
d=$(toml_tree ok 'exclude_globs = [' '  "a/**",   # reason: generated' ']' 'exclude_re = [' '  "x",   # reason: formatting' ']')
run_tree "$d"
[[ $rc -eq 0 ]] || check "mutants.toml with reasons failed: $out"
d=$(toml_tree noreason 'exclude_globs = [' '  "a/**",   # reason: generated' '  "b/**",' ']')
run_tree "$d"
[[ $rc -ne 0 ]] && grep -q 'mutants.toml:3:' <<<"$out" || check "a glob without a reason passed or lacks file:line: $out"
d=$(toml_tree noreason-re 'exclude_re = [' '  "x",' ']')
run_tree "$d"
[[ $rc -ne 0 ]] && grep -q 'mutants.toml:2:' <<<"$out" || check "an exclude_re without a reason passed or lacks file:line: $out"

[[ $fail -eq 0 ]] && echo "mutants_skips: ok"
exit "$fail"
