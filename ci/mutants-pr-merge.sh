#!/usr/bin/env bash
# Gate of the sharded PR mutation run (D18a): merge the `mutants.out` of every shard and fail on any missed mutant.
#
#   ci/mutants-pr-merge.sh <dir>...
#
# Each dir is a `mutants.out` directory or a directory containing one (a downloaded `mutants-pr-shard-k` artifact).
# A shard without an outcomes.json ran no mutants (an empty shard); a shard that crashed is caught by the workflow
# (the gate job also fails when a shard job did not succeed). Counts and every missed mutant go to stdout and, as
# Markdown, to ${REPORT_FILE:-} when set. A timeout counts as caught, unviable mutants are ignored (the same rules as
# `ci/mutants-gate.sh pr`). Exit 0 = no missed mutant, 2 = missed mutants.
set -euo pipefail
command -v jq >/dev/null || { echo "mutants-pr-merge: jq is required" >&2; exit 1; }
[[ $# -ge 1 ]] || { echo "usage: $0 <dir>..." >&2; exit 64; }

files=()
for d in "$@"; do
    if [[ -f $d/outcomes.json ]]; then
        files+=("$d/outcomes.json")
    elif [[ -f $d/mutants.out/outcomes.json ]]; then
        files+=("$d/mutants.out/outcomes.json")
    fi
done

merged=$(mktemp)
trap 'rm -f "$merged"' EXIT
if [[ ${#files[@]} -eq 0 ]]; then
    echo '[]' >"$merged"
else
    for f in "${files[@]}"; do
        jq '[.outcomes[] | select(.scenario | type == "object") | {name: .scenario.Mutant.name, summary: .summary}]' "$f"
    done | jq -s 'add // []' >"$merged"
fi
count() { jq --arg s "$1" '[.[] | select(.summary == $s)] | length' "$merged"; }
caught=$(count CaughtMutant)
timeout=$(count Timeout)
missed=$(count MissedMutant)
unviable=$(count Unviable)

{
    if [[ $missed -eq 0 ]]; then verdict=PASS; else verdict=FAIL; fi
    echo "**$verdict**: $missed missed mutant(s) in changed code over $# shard(s) ($((${#files[@]})) with results)."
    echo
    echo "| Outcome | Mutants |"
    echo "|---|---:|"
    echo "| caught | $caught |"
    echo "| timeout (counted as caught) | $timeout |"
    echo "| missed | $missed |"
    echo "| unviable (ignored) | $unviable |"
    if [[ $missed -gt 0 ]]; then
        echo
        echo "Missed mutants:"
        echo
        jq -r '.[] | select(.summary == "MissedMutant") | "- `\(.name)`"' "$merged"
    fi
} | tee -a "${REPORT_FILE:-/dev/null}"

[[ $missed -eq 0 ]] || { echo "mutants-pr-merge: FAIL, $missed missed mutant(s) in changed code" >&2; exit 2; }
