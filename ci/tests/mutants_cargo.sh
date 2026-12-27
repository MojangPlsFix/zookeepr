#!/usr/bin/env bash
# ci/mutants-cargo.sh against a stub `cargo`: what a mutant builds and runs, in which order, and that the outcome is the one
# cargo-mutants would have seen without it.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_cargo: FAIL: $*" >&2; fail=1; }

# Logs its arguments and exits with the code of the first line of $work/rules whose pattern they match, else 0.
cat >"$work/cargo" <<'S'
#!/usr/bin/env bash
echo "$*" >>"$(dirname "$0")/calls"
while read -r code pattern; do
    if [[ -n $code && "$*" == $pattern ]]; then exit "$code"; fi
done <"$(dirname "$0")/rules"
S
chmod +x "$work/cargo"
export MUTANTS_REAL_CARGO=$work/cargo

args=(nextest run --verbose --package=x@0.1.0 --locked --lib --bins '--test=fast_*')
build=(nextest run --no-run "${args[@]:2}")
tests=("${args[@]}" --profile=mutants)

# case_ NAME FILE(- for none) RULES WANT_BUILD_EXIT WANT_TEST_EXIT(- when the build fails) WANT_CALLS
case_() {
    local name=$1 file=$2 rc
    rm -rf "$work/tree" "$work/calls"
    mkdir -p "$work/tree/crates/x/src/vm/config" "$work/tree/crates/x/tests"
    touch "$work/tree/crates/x/tests/"{fast_config,fast_usage_http,fast_usage_creds,fast_tables,fast_log_layout,cli_http}.rs
    mkdir -p "$work/tree/crates/x/src/usage"
    : >"$work/calls"
    printf '%s\n' "$3" >"$work/rules"
    [[ $file == - ]] || echo 'true /* ~ changed by cargo-mutants ~ */' >"$work/tree/crates/x/src/$file"
    rc=0
    (cd "$work/tree" && "$root/ci/mutants-cargo.sh" "${build[@]}") >/dev/null || rc=$?
    [[ $rc == "$4" ]] || check "$name: the build phase exited $rc, expected $4"
    if [[ $5 != - ]]; then
        rc=0
        (cd "$work/tree" && "$root/ci/mutants-cargo.sh" "${tests[@]}") >/dev/null || rc=$?
        [[ $rc == "$5" ]] || check "$name: the test phase exited $rc, expected $5"
    fi
    [[ $(<"$work/calls") == "$6" ]] || check "$name: ran"$'\n'"$(<"$work/calls")"$'\n'"expected"$'\n'"$6"
}

unit='nextest run --verbose --package=x@0.1.0 --locked --lib'
own="$unit --profile=mutants -E test(/^vm::tabs(::|\$)/)"
others="$unit --profile=mutants -E not test(/^vm::tabs(::|\$)/)"
case_ "the baseline" - "" 0 0 "${build[*]}"$'\n'"${tests[*]}"
case_ "caught in its own module" vm/tabs.rs "100 *-E test(*" 0 100 "$unit --no-run"$'\n'"$own"
case_ "caught in another module" vm/tabs.rs "100 *-E not test(*" 0 100 "$unit --no-run"$'\n'"$own"$'\n'"$others"
rest="$unit --no-run"$'\n'"$own"$'\n'"$others"$'\n'"${build[*]}"
case_ "caught by a fast target" vm/tabs.rs "100 *-E not kind(lib)" 0 100 "$rest"$'\n'"${tests[*]} -E not kind(lib)"
case_ "missed" vm/tabs.rs "" 0 0 "$rest"$'\n'"${tests[*]} -E not kind(lib)"
case_ "does not compile" vm/tabs.rs "101 *--no-run*" 101 - "$unit --no-run"
case_ "a fast target does not compile" vm/tabs.rs "101 *--no-run*--bins*" 101 - "$rest"
# nextest itself in trouble is no verdict: the test phase runs the whole suite.
case_ "nextest fails" vm/tabs.rs "104 *-E*test(*" 0 0 "$rest"$'\n'"${tests[*]}"
# The targets named after the module, before the rest is built.
near() { echo "nextest run --verbose --package=x@0.1.0 --locked $* --profile=mutants"; }
units() { echo "$unit --no-run"$'\n'"$unit --profile=mutants -E test(/^$1(::|\$)/)"$'\n'"$unit --profile=mutants -E not test(/^$1(::|\$)/)"; }
case_ "caught by the target of its name" usage/http.rs "100 *--test=fast_usage_http --profile*" 0 100 \
    "$(units usage::http)"$'\n'"$(near --test=fast_usage_http)"
case_ "caught by the target of the module it is in" vm/config/load.rs "100 *--test=fast_config --profile*" 0 100 \
    "$(units vm::config::load)"$'\n'"$(near --test=fast_config)"
case_ "several targets, none catches it" usage/merge.rs "" 0 0 \
    "$(units usage::merge)"$'\n'"$(near --test=fast_usage_creds --test=fast_usage_http)"$'\n'"${build[*]}"$'\n'"${tests[*]} -E not kind(lib)"
case_ "the target of its name does not compile" log.rs "101 *--test=fast_log_layout*"$'\n'"101 *--no-run*--bins*" 101 - \
    "$(units log)"$'\n'"$(near --test=fast_log_layout)"$'\n'"${build[*]}"

case_ "the root of a module" vm/mod.rs "100 *-E test(/^vm(::|*" 0 100 "$unit --no-run"$'\n'"$unit --profile=mutants -E test(/^vm(::|\$)/)"
case_ "the root of the crate" lib.rs "100 *-E all()" 0 100 "$unit --no-run"$'\n'"$unit --profile=mutants -E all()"

rm -rf "$work/tree/crates" && : >"$work/calls"
(cd "$work/tree" && mkdir -p crates/x/src && "$root/ci/mutants-cargo.sh" metadata --locked) >/dev/null
[[ $(<"$work/calls") == "metadata --locked" ]] || check "another command is passed on unchanged"

((fail)) || echo "mutants_cargo: ok"
exit "$fail"
