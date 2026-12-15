#!/usr/bin/env bash
# AC-BUILD-26: ci/mutants-filter-check.sh on the fixture workspace ci/mutants-fixtures/filter/ (targets fast_codec,
# e2e_survive, pty_probe and ui with `required-features = ["ui-test"]`) and on broken variants of it.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_filter: FAIL: $*" >&2; fail=1; }
command -v jq >/dev/null || { echo "mutants_filter: jq is required" >&2; exit 1; }

fresh() { # NAME -> copy of the fixture in $work/NAME
    mkdir -p "$work/$1"
    cp -r "$root/ci/mutants-fixtures/filter/." "$work/$1/"
}
run_check() { # DIR -> rc, out
    set +e
    out=$(cd "$1" && MUTANTS_FILTER_ROOT=$1 "$root/ci/mutants-filter-check.sh" 2>&1)
    rc=$?
    set -e
}
listed() { # DIR PROFILE -> binary names with at least one matching test, one per line
    (cd "$1" && cargo nextest list --profile "$2" --message-format json 2>/dev/null) \
        | jq -r '."rust-suites" | to_entries[] | select([.value.testcases[] | select(."filter-match".status == "matches")] | length > 0) | .value."binary-name"' | sort
}

fresh ok
mutants=$(listed "$work/ok" mutants)
want=$'fast_codec\nfx'
[[ $mutants == "$want" ]] || check "profile mutants lists: $(tr '\n' ' ' <<<"$mutants"), expected: fx fast_codec (units + fast_*)"
everything=$(listed "$work/ok" default)
for t in fast_codec e2e_survive pty_probe fx; do
    grep -qx "$t" <<<"$everything" || check "the default profile does not list $t"
done
grep -qx ui <<<"$everything" && check "the ui target is listed without its ui-test feature"
run_check "$work/ok"
[[ $rc -eq 0 ]] || check "the fixture fails the filter check: $out"
grep -q 'mutants-filter: ok (suite' <<<"$out" || check "no timing in the ok output: $out"

fresh wide
sed -i 's|^default-filter = .*|default-filter = "all()"|' "$work/wide/.config/nextest.toml"
run_check "$work/wide"
[[ $rc -ne 0 ]] && grep -q "selects integration target 'e2e_survive', which is not named fast_" <<<"$out" || check "a filter admitting every target passed: $out"

fresh testkit
echo '// drives zookeepr_testkit::Harness' >>"$work/testkit/crates/fx/tests/fast_codec.rs"
run_check "$work/testkit"
[[ $rc -ne 0 ]] && grep -q 'fast_codec.rs is a fast_\* target and imports zookeepr-testkit' <<<"$out" || check "a fast_* target using the testkit passed: $out"

fresh features
mkdir -p "$work/features/.cargo"
printf 'additional_cargo_args = ["--features", "test-hooks"]\n' >"$work/features/.cargo/mutants.toml"
run_check "$work/features"
[[ $rc -ne 0 ]] && grep -q 'enables features' <<<"$out" || check "mutants.toml enabling features passed: $out"
fresh features-comment
mkdir -p "$work/features-comment/.cargo"
printf '# never --features test-hooks or ui-test here\nadditional_cargo_args = ["--locked"]\n' >"$work/features-comment/.cargo/mutants.toml"
run_check "$work/features-comment"
[[ $rc -eq 0 ]] || check "a comment naming the features failed: $out"

fresh trailing
mkdir -p "$work/trailing/.cargo"
printf 'exclude_re = [\n  "test_hook_route",  # compiled only with `test-hooks`\n]\nadditional_cargo_args = ["--locked"]  # never --features here\n' >"$work/trailing/.cargo/mutants.toml"
run_check "$work/trailing"
[[ $rc -eq 0 ]] || check "trailing comments naming the features failed: $out"
fresh fixtures-path
echo 'fn fixtures() -> &'"'"'static str { "crates/zookeepr-testkit/fixtures/fonts" }' >>"$work/fixtures-path/crates/fx/tests/fast_codec.rs"
run_check "$work/fixtures-path"
[[ $rc -eq 0 ]] || check "a path into the testkit fixtures was taken for an import: $out"

[[ $fail -eq 0 ]] && echo "mutants_filter: ok"
exit "$fail"
