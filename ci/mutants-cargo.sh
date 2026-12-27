#!/usr/bin/env bash
# `cargo` as cargo-mutants calls it in a mutation run (ci/mutants-gate.sh sets CARGO to this, MUTANTS_REAL_CARGO to the real
# one). It answers sooner, never differently: nine of ten caught mutants fail a unit test of their own crate, most of them
# one of their own module, and nearly all others a target named after it, so those run first and before the rest is compiled.
#
#   build phase of a mutant   compile the crate's unit tests alone, then run those of the mutated module, then the others,
#                             then build and run the `fast_*` targets with the module's name (`usage/http.rs`:
#                             `fast_usage_http`). One fails: the mutant is caught, nothing else is built. All pass: build the
#                             rest, as asked.
#   test phase                caught above: fail at once. Otherwise the tests that did not run yet: the `fast_*` targets.
#
# Everything else goes through unchanged: the listing, and the baseline, which builds and runs the whole suite and sets the
# timeout. A mutant that does not compile fails the build phase as before (unviable). A test that hangs is ended by the
# nextest profile `mutants` (20 s), which is a failed test.
set -uo pipefail

cargo=${MUTANTS_REAL_CARGO:?MUTANTS_REAL_CARGO is the cargo to run}
[[ ${1:-} == nextest && ${2:-} == run ]] || exec "$cargo" "$@"

# The scratch tree this runs in holds one mutation, marked by cargo-mutants, or none (the baseline).
roots=()
for d in crates/*/src src; do [[ -d $d ]] && roots+=("$d"); done
file=$(grep -rlF --include='*.rs' '/* ~ changed by cargo-mutants ~ */' "${roots[@]}" | head -n1)
[[ -n $file ]] || exec "$cargo" "$@"

verdict=target/mutants-first-tests # what the build phase found: `caught` or `passed`
readonly TEST_RUN_FAILED=100      # nextest's exit code

if [[ " $* " != *' --no-run '* ]]; then
    case $(cat "$verdict" 2>/dev/null) in
    caught)
        echo "mutants-cargo: caught in the build phase, see above"
        exit "$TEST_RUN_FAILED"
        ;;
    passed) exec "$cargo" "$@" -E 'not kind(lib)' ;;
    *) exec "$cargo" "$@" ;;
    esac
fi

mkdir -p target
rm -f "$verdict"
unit=()
for arg in "$@"; do
    case $arg in --no-run | --bins | --test=*) ;; *) unit+=("$arg") ;; esac
done
"$cargo" "${unit[@]}" --no-run || exit

# crates/x/src/vm/tabs.rs -> vm::tabs, …/vm/mod.rs -> vm, …/lib.rs -> no module of its own.
module=${file#*src/}
module=${module%.rs}
module=${module%/mod}
module=${module//\//::}
filters=('all()')
[[ $module == lib ]] || filters=("test(/^${module}(::|\$)/)" "not test(/^${module}(::|\$)/)")

# The targets with the module's own name in theirs, else with that of a module it is in.
named=()
rest=$module
while [[ -n $rest && ${#named[@]} -eq 0 ]]; do
    for target in "${file%%/src/*}"/tests/fast_*.rs; do
        target=${target##*/}
        target=${target%.rs}
        [[ ${target}_ == *_"${rest##*::}"_* ]] && named+=("--test=$target")
    done
    [[ $rest == *::* ]] && rest=${rest%::*} || rest=
done

result=passed
# first ARGS…: these tests now; ends the build phase when one fails.
first() {
    "$cargo" "$@"
    local rc=$?
    if [[ $rc -eq $TEST_RUN_FAILED ]]; then
        echo caught >"$verdict"
        exit 0
    fi
    # Anything else says nothing about the mutant: the test phase then runs the whole suite.
    [[ $rc -eq 0 ]] || result=
}
for filter in "${filters[@]}"; do
    first "${unit[@]}" --profile=mutants -E "$filter"
done
if ((${#named[@]})); then
    near=()
    for arg in "${unit[@]}"; do [[ $arg == --lib ]] || near+=("$arg"); done
    first "${near[@]}" "${named[@]}" --profile=mutants
fi
[[ -z $result ]] || echo "$result" >"$verdict"
exec "$cargo" "$@"
