#!/usr/bin/env bash
# Shard plan of the PR mutation gate (D18a, PLAN §Mutation testing "CI"): how many shards does this diff need?
#
#   ci/mutants-pr-plan.sh <diff-file>     count the mutants `cargo mutants --in-diff <diff-file>` would test
#   ci/mutants-pr-plan.sh --count N       plan for N mutants (no cargo-mutants; the unit tests use it)
#
# shards = clamp(ceil(count / MUTANTS_PR_PER_SHARD), 1, MUTANTS_PR_MAX_SHARDS); defaults 150 and 16. A mutant costs about
# 8-10 s of wall time at --jobs 2 (the build is the target-filtered incremental one of .cargo/mutants.toml and
# ci/mutants-gate.sh; measured locally: 18 s → 8 s of build per mutant), so a shard of 150 finishes in about 15 min and a
# capped one stays inside the 60 min timeout up to ~6 000 mutants. The cap of 16 may queue a few shards behind the 20 concurrent
# jobs of the account (ci.yml starts 12 jobs; the shards start once the checks job is done, when most have finished). A
# larger diff makes the shards bigger (and slower) instead of failing the plan. Zero mutants (docs, tests, excluded
# code) is one shard, which passes in a minute.
# Prints `count=N`, `shards=S` and `matrix=[0,1,..]` lines; with GITHUB_OUTPUT set they are appended there too.
set -euo pipefail

per_shard=${MUTANTS_PR_PER_SHARD:-150}
max_shards=${MUTANTS_PR_MAX_SHARDS:-16}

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
