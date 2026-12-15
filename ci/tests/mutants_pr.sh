#!/usr/bin/env bash
# The sharded PR mutation gate: ci/mutants-pr-plan.sh (how many shards) and ci/mutants-pr-merge.sh (fail on any missed
# mutant across shards), on canned counts and the outcomes of ci/mutants-fixtures/outcomes/.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
fx=$root/ci/mutants-fixtures/outcomes
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_pr: FAIL: $*" >&2; fail=1; }

# ---- plan: shards = clamp(ceil(count / 150), 1, 16) ----
plan() { # COUNT WANT_SHARDS WANT_MATRIX
    local out
    out=$("$root/ci/mutants-pr-plan.sh" --count "$1")
    grep -qx "count=$1" <<<"$out" || check "plan $1: count line missing: $out"
    grep -qx "shards=$2" <<<"$out" || check "plan $1: expected shards=$2, got: $out"
    grep -qxF "matrix=$3" <<<"$out" || check "plan $1: expected matrix=$3, got: $out"
}
plan 0 1 '[0]'
plan 1 1 '[0]'
plan 150 1 '[0]'
plan 151 2 '[0,1]'
plan 300 2 '[0,1]'
plan 301 3 '[0,1,2]'
plan 1889 13 '[0,1,2,3,4,5,6,7,8,9,10,11,12]'
plan 2400 16 '[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15]'
plan 2401 16 '[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15]'
plan 100000 16 '[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15]'
got=$(MUTANTS_PR_PER_SHARD=10 MUTANTS_PR_MAX_SHARDS=3 "$root/ci/mutants-pr-plan.sh" --count 25 | grep '^shards=')
[[ $got == shards=3 ]] || check "tunables ignored: $got"
got=$(MUTANTS_PR_PER_SHARD=10 MUTANTS_PR_MAX_SHARDS=30 "$root/ci/mutants-pr-plan.sh" --count 25 | grep '^shards=')
[[ $got == shards=3 ]] || check "per-shard size ignored: $got"
GITHUB_OUTPUT=$work/out "$root/ci/mutants-pr-plan.sh" --count 600 >/dev/null
[[ $(cat "$work/out") == $'count=600\nshards=4\nmatrix=[0,1,2,3]' ]] || check "GITHUB_OUTPUT: $(cat "$work/out")"
: >"$work/empty.diff"
[[ $("$root/ci/mutants-pr-plan.sh" "$work/empty.diff" | tr '\n' ' ') == 'count=0 shards=1 matrix=[0] ' ]] || check "an empty diff is not one empty shard"
if "$root/ci/mutants-pr-plan.sh" --count x >/dev/null 2>&1; then check "a non-numeric count passed"; fi
if "$root/ci/mutants-pr-plan.sh" >/dev/null 2>&1; then check "no arguments passed"; fi

# ---- merge ----
shard() { # NAME FIXTURE -> $work/NAME/mutants.out/outcomes.json
    mkdir -p "$work/$1/mutants.out"
    cp "$fx/$2.json" "$work/$1/mutants.out/outcomes.json"
}
merge() { # NAME WANT_RC DIR...
    local name=$1 want=$2 rc
    shift 2
    set +e
    REPORT_FILE=$work/report.md "$root/ci/mutants-pr-merge.sh" "$@" >"$work/log" 2>&1
    rc=$?
    set -e
    [[ $rc -eq $want ]] || check "$name: exit $rc, expected $want: $(cat "$work/log")"
}
shard a caught-only; shard b caught-timeout; shard c timeout-missed; shard d unviable-only
mkdir -p "$work/empty"
merge "caught only" 0 "$work/a"
merge "timeouts count as caught" 0 "$work/b"
merge "unviable only" 0 "$work/d"
merge "one missed shard among clean ones" 2 "$work/a" "$work/b" "$work/c" "$work/d" "$work/empty"
grep -q '^- `missed 0`' "$work/report.md" || check "the missed mutant is not listed: $(cat "$work/report.md")"
grep -q '^\*\*FAIL\*\*: 1 missed' "$work/report.md" || check "report verdict: $(head -1 "$work/report.md")"
merge "empty shards only" 0 "$work/empty"
merge "clean shards, md" 0 "$work/a" "$work/b" "$work/d" "$work/empty"
grep -q '^\*\*PASS\*\*: 0 missed' "$work/report.md" || check "pass verdict: $(head -1 "$work/report.md")"
grep -qE '^\| caught \| 5 \|$' "$work/report.md" || check "caught total over shards: $(cat "$work/report.md")"
grep -qE '^\| timeout .*\| 1 \|$' "$work/report.md" || check "timeout total: $(cat "$work/report.md")"
# a directory that is itself a mutants.out
mkdir -p "$work/direct" && cp "$fx/timeout-missed.json" "$work/direct/outcomes.json"
merge "a mutants.out given directly" 2 "$work/direct"
if "$root/ci/mutants-pr-merge.sh" >/dev/null 2>&1; then check "no arguments passed"; fi

[[ $fail -eq 0 ]] && echo "mutants_pr: ok"
exit "$fail"
