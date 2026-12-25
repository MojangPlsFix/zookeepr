#!/usr/bin/env bash
# Shard plan of the PR mutation gate (D18a, PLAN §Mutation testing "CI"): how many shards does this diff need?
#
#   ci/mutants-pr-plan.sh <diff-file>     count the mutants `cargo mutants --in-diff <diff-file>` would test
#   ci/mutants-pr-plan.sh --count N       plan for N mutants (no cargo-mutants; the unit tests use it)
#
# shards = clamp(ceil(count / MUTANTS_PR_PER_SHARD), 1, MUTANTS_PR_MAX_SHARDS); defaults 40 and 8. A mutant takes 9 to 14 s
# on a hosted runner at --jobs 2 (alpha 6: 143 in 22 to 34 min), so a shard of 40 ends in under 10 min, with the other jobs
# of the pull request. All of alpha 6 was 340 mutants in the critical modules. The cap leaves runners for those jobs (20 at
# once per account); a larger diff makes the shards bigger instead of failing the plan, up to about 2 000 mutants in
# the 60 min timeout. Zero mutants is one shard, which passes in a minute.
# Prints `count=N`, `shards=S` and `matrix=[0,1,..]` lines; with GITHUB_OUTPUT set they are appended there too.
set -euo pipefail

per_shard=${MUTANTS_PR_PER_SHARD:-40}
max_shards=${MUTANTS_PR_MAX_SHARDS:-8}

if [[ ${1:-} == --count ]]; then
    count=${2:?usage: $0 --count N}
elif [[ $# -eq 1 ]]; then
    diff=$1
    if [[ ! -s $diff ]]; then
        count=0
    else
        listing=$(cargo mutants --list --in-diff "$diff") || { echo "mutants-pr-plan: cargo mutants --list failed" >&2; exit 1; }
        count=$(grep -c . <<<"$listing" || true)
    fi
else
    echo "usage: $0 <diff-file> | $0 --count N" >&2
    exit 64
fi
[[ $count =~ ^[0-9]+$ ]] || { echo "mutants-pr-plan: bad count '$count'" >&2; exit 64; }

shards=$(((count + per_shard - 1) / per_shard))
((shards >= 1)) || shards=1
((shards <= max_shards)) || shards=$max_shards
matrix=$(seq -s, 0 $((shards - 1)))
lines=("count=$count" "shards=$shards" "matrix=[$matrix]")
printf '%s\n' "${lines[@]}"
if [[ -n ${GITHUB_OUTPUT:-} ]]; then printf '%s\n' "${lines[@]}" >>"$GITHUB_OUTPUT"; fi
