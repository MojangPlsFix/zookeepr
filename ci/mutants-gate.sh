#!/usr/bin/env bash
# Mutation gate (D18a, PLAN §Mutation testing, "Gate script exit rules").
#
#   ci/mutants-gate.sh pr <diff-file> [cargo-mutants args…]   PR gate / `just mutants-diff`
#   ci/mutants-gate.sh shard [cargo-mutants args…]            nightly shard (publish results, fail only on errors)
#   ci/mutants-gate.sh deps                                   build what a mutant build builds in ./target (fills the
#                                                             dependency cache that MUTANTS_COPY_TARGET=true copies)
#
# cargo-mutants exit codes: 0 clean, 1 usage, 2 missed mutants, 3 timeouts only, 4 baseline failing, 5/6 bad diff,
# 70 internal error.
#   pr:    passes on 0, and on 3 when outcomes.json shows no missed mutant (a timeout counts as caught); fails on
#          2, 4, 5, 6, 1, 70. A diff without mutants (docs, tests, excluded code) is a pass.
#   shard: passes on 0, 2 and 3 so the results get published; fails on the rest.
# Test binaries run under ci/mutants-limit-mem.sh (an address-space limit, so an allocating endless loop is caught, not fatal).
# The diff file is read once into a temp file, so `<(git diff …)` works. Output goes to ${MUTANTS_OUTPUT:-.}/mutants.out.
# Build cost per mutant (measured: 47 CPU s → 7 s per `zookeepr` mutant with all three): the target filter in
# .cargo/mutants.toml, incremental builds (each scratch tree rebuilds one crate many times) and no debuginfo.
# MUTANTS_COPY_TARGET=true (CI) copies ./target, the dependencies restored by rust-cache, into each scratch tree.
set -euo pipefail

usage() { echo "usage: $0 pr <diff-file> [cargo-mutants args…] | $0 shard [cargo-mutants args…] | $0 deps" >&2; exit 64; }
[[ $# -ge 1 ]] || usage
mode=$1
shift

# Nextest exits non-zero for an empty selection; a crate without unit tests yet is not a failing baseline.
export NEXTEST_NO_TESTS=${NEXTEST_NO_TESTS:-pass}
export CARGO_MUTANTS_MINIMUM_TEST_TIMEOUT=${CARGO_MUTANTS_MINIMUM_TEST_TIMEOUT:-10}
# A scratch tree rebuilds the mutated crate once per mutant: incremental compilation reuses most of it (CI sets
# CARGO_INCREMENTAL=0 for its one-shot builds), and nobody debugs a mutant build.
export CARGO_INCREMENTAL=1
export CARGO_PROFILE_DEV_DEBUG=0
# Scratch copies have no third_party/: link the libghostty-vt archive built here (ghostty-vt-sys build.rs).
# Scratch trees build their own target/ (GBs each): keep them on disk, not on a /tmp tmpfs (CI: the runner's temp dir).
export TMPDIR=${MUTANTS_TMPDIR:-${RUNNER_TEMP:-$PWD/target}/mutants-tmp}
mkdir -p "$TMPDIR"
copy_target=${MUTANTS_COPY_TARGET:-false}
[[ $copy_target == true || $copy_target == false ]] || { echo "mutants-gate: MUTANTS_COPY_TARGET must be true or false" >&2; exit 64; }
case $(realpath "$TMPDIR")/ in
"$(realpath -m "$PWD/target")"/*)
    # Each scratch tree would copy the ones made before it.
    [[ $copy_target == false ]] || { echo "mutants-gate: MUTANTS_COPY_TARGET=true needs MUTANTS_TMPDIR outside target/" >&2; exit 64; }
    ;;
esac
export GHOSTTY_VT_LIB_DIR=${GHOSTTY_VT_LIB_DIR:-$PWD/target/ghostty-vt}
# MUTANTS_SKIP_VT_LIB=1: the tree under test is a fixture that does not link libghostty-vt (the canary, the selftests).
# Built only before a build: a diff without mutants needs none (the Zig build takes minutes).
vt_lib() {
    if [[ -z ${MUTANTS_SKIP_VT_LIB:-} && ! -f $GHOSTTY_VT_LIB_DIR/x86_64-linux-gnu/lib/libghostty-vt.a ]]; then
        just vt-lib x86_64-linux-gnu
    fi
}
# Test binaries run under an address-space limit (ci/mutants-limit-mem.sh): a mutant that loops while pushing into a
# Vec must fail its test, not starve the machine (cargo-mutants' timeout only fires after seconds of allocation).
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/mutants-limit-mem.sh
out=${MUTANTS_OUTPUT:-.}
mkdir -p "$out"

command -v jq >/dev/null || { echo "mutants-gate: jq is required" >&2; exit 1; }

# cargo-mutants never copies a gitignored path, target/ included, so copying target/ means copying every ignored file
# (in CI: third_party/ and the restored target/; mutants.out and .git stay out). Its command line refuses
# --copy-target beside --gitignore, so copy_target comes from a copy of .cargo/mutants.toml.
copy_args=()
if [[ $copy_target == true ]]; then
    config=$TMPDIR/mutants-copy-target.toml
    { echo "copy_target = true"; cat .cargo/mutants.toml; } >"$config"
    copy_args=(--config "$config" --gitignore=false)
fi

run_mutants() {
    vt_lib
    set +e
    cargo mutants --output "$out" --jobs "${MUTANTS_JOBS:-2}" "${copy_args[@]}" "$@"
    rc=$?
    set -e
}

# missed COUNT from the outcomes of the last run (0 when there is no outcomes.json, e.g. no mutants).
missed_count() {
    local f=$out/mutants.out/outcomes.json
    [[ -f $f ]] || { echo 0; return; }
    jq '.missed // 0' "$f"
}

case $mode in
pr)
    [[ $# -ge 1 ]] || usage
    diff_src=$1
    shift
    diff=$(mktemp)
    trap 'rm -f "$diff"' EXIT
    cat "$diff_src" >"$diff"
    if [[ ! -s $diff ]]; then
        echo "mutants-gate: empty diff, nothing to mutate"
        exit 0
    fi
    # No mutant in this diff (or this shard of it): nothing to build. A listing error falls through to the real run,
    # which reports it.
    if listing=$(cargo mutants --list --in-diff "$diff" "$@") && [[ -z $listing ]]; then
        echo "mutants-gate: pass (no mutants in the changed code)"
        exit 0
    fi
    run_mutants --in-diff "$diff" "$@"
    case $rc in
    0) echo "mutants-gate: pass (no missed mutants)" ;;
    3)
        missed=$(missed_count)
        if [[ $missed -eq 0 ]]; then
            echo "mutants-gate: pass (timeouts only; a timeout counts as caught)"
        else
            echo "mutants-gate: FAIL, $missed missed mutant(s) in changed code" >&2
            exit 2
        fi
        ;;
    2) echo "mutants-gate: FAIL, missed mutants in changed code (see $out/mutants.out/missed.txt)" >&2; exit 2 ;;
    4) echo "mutants-gate: FAIL, the baseline (unmutated) test run fails" >&2; exit 4 ;;
    5 | 6) echo "mutants-gate: FAIL, cargo-mutants rejected the diff (exit $rc)" >&2; exit "$rc" ;;
    *) echo "mutants-gate: FAIL, cargo-mutants exited $rc" >&2; exit 1 ;;
    esac
    ;;
shard)
    run_mutants "$@"
    case $rc in
    0 | 2 | 3) echo "mutants-gate: shard finished (cargo-mutants exit $rc); the ratio is judged by mutants-report.sh" ;;
    *) echo "mutants-gate: FAIL, cargo-mutants exited $rc" >&2; exit 1 ;;
    esac
    ;;
deps)
    # The build of a mutant: the same cargo arguments (.cargo/mutants.toml `additional_cargo_args`) and environment.
    mapfile -t args < <(sed -n 's/^additional_cargo_args *= *\[\([^]]*\)\].*/\1/p' .cargo/mutants.toml | grep -o '"[^"]*"' | tr -d '"')
    ((${#args[@]})) || { echo "mutants-gate: no additional_cargo_args in .cargo/mutants.toml" >&2; exit 1; }
    vt_lib
    cargo nextest run --no-run --workspace "${args[@]}"
    ;;
*) usage ;;
esac
