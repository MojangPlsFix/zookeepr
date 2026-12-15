#!/usr/bin/env bash
# Canary for the mutation gate (D18a): proves the gate script reacts correctly, so a green `mutants-pr` means something.
#   red    an untested function            -> gate exits 2 (missed mutant)
#   green  the same function, tested       -> gate exits 0
#   hang   hang-prone code, tested         -> gate exits 0 and outcomes.json shows >= 1 timeout (counted as caught)
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# CASE EXPECTED_EXIT -> runs the gate on a fresh copy of the fixture with CASE as src/lib.rs, in `pr` mode.
run_case() {
    local name=$1 want=$2 dir=$work/$1 rc
    mkdir -p "$dir/src"
    cp -r "$root/ci/canary/Cargo.toml" "$root/ci/canary/Cargo.lock" "$root/ci/canary/.cargo" "$dir/"
    cp "$root/ci/canary/cases/$name.rs" "$dir/src/lib.rs"
    (cd "$dir" && git -c core.safecrlf=false diff --no-index -- /dev/null src/lib.rs >diff.patch || true)
    [[ -s $dir/diff.patch ]] || { echo "canary[$name]: could not build the diff" >&2; exit 1; }
    set +e
    (cd "$dir" && MUTANTS_SKIP_VT_LIB=1 CARGO_MUTANTS_MINIMUM_TEST_TIMEOUT=5 "$root/ci/mutants-gate.sh" pr diff.patch >gate.log 2>&1)
    rc=$?
    set -e
    if [[ $rc -ne $want ]]; then
        echo "canary[$name]: gate exited $rc, expected $want" >&2
        sed 's/^/  | /' "$dir/gate.log" >&2
        exit 1
    fi
    echo "canary[$name]: gate exited $rc as expected"
}

run_case red 2
missed=$work/red/mutants.out/missed.txt
[[ -s $missed ]] || { echo "canary[red]: missed.txt is empty, the gate went red without a missed mutant" >&2; exit 1; }
echo "canary[red]: missed: $(head -n1 "$missed")"
run_case green 0
[[ ! -s $work/green/mutants.out/missed.txt ]] || { echo "canary[green]: missed.txt is not empty" >&2; exit 1; }
run_case hang 0
timeouts=$(jq '.timeout // 0' "$work/hang/mutants.out/outcomes.json")
[[ $timeouts -ge 1 ]] || { echo "canary[hang]: no mutant timed out, the hang fixture proves nothing" >&2; exit 1; }
echo "canary[hang]: $timeouts mutant(s) timed out and counted as caught"

# The nightly judge reads the same real outcomes: red falls below 90 %, hang (timeouts counted as caught) is 100 %.
if REPORT_DIR=$work/report-red "$root/ci/mutants-report.sh" "$work/red" >/dev/null 2>&1; then
    echo "canary[report]: the report passed the red case" >&2
    exit 1
fi
REPORT_DIR=$work/report-hang "$root/ci/mutants-report.sh" "$work/hang" >/dev/null \
    || { echo "canary[report]: the report failed the hang case (a timeout must count as caught)" >&2; exit 1; }
grep -q 'ratio 100.0 %' "$work/report-hang/report.md" || { echo "canary[report]: hang ratio is not 100 %" >&2; exit 1; }
grep -q 'is_adult' "$work/report-red/report.md" || { echo "canary[report]: the missed mutant is not listed" >&2; exit 1; }
echo "canary[report]: red fails, hang is 100 %"
echo "mutants-canary: ok"
