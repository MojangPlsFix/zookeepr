#!/usr/bin/env bash
# Runtime budget of a PR job chain (testing/E2E.md §1.3): fails with `budget exceeded` when more than <limit> seconds
# passed since the `<since-job>` job of this run started (the build job). Time waiting for a runner does not count: neither
# before the build job nor between it and this job, where a busy day (a nightly started beside this run) can cost minutes.
#   ci/budget.sh <since-job> <limit-seconds> <warm>
# The budget is for a warm cache: with <warm> other than `true` (the build job's rust-cache missed) the elapsed time is
# reported and nothing is enforced. Needs GITHUB_TOKEN (`actions: read`), curl and jq. BUDGET_JOBS_FILE (a saved
# jobs-API response) and BUDGET_NOW (epoch seconds) replace the API call and the clock for ci/tests/budget.sh.
set -euo pipefail

since=${1:?usage: ci/budget.sh <since-job> <limit-seconds> <warm>}
limit=${2:?}
warm=${3:-false}

jobs_file=${BUDGET_JOBS_FILE:-}
if [[ -z $jobs_file ]]; then
    jobs_file=$(mktemp)
    trap 'rm -f "$jobs_file"' EXIT
    curl --fail --silent --show-error --retry 3 \
        -H "Authorization: Bearer ${GITHUB_TOKEN:?GITHUB_TOKEN is required}" -H 'Accept: application/vnd.github+json' \
        -o "$jobs_file" "${GITHUB_API_URL:-https://api.github.com}/repos/${GITHUB_REPOSITORY:?}/actions/runs/${GITHUB_RUN_ID:?}/jobs?filter=latest&per_page=100"
fi
started=$(jq -r --arg n "$since" '[.jobs[] | select(.name == $n) | .started_at] | max // empty' "$jobs_file")
[[ -n $started ]] || { echo "budget: no job named \`$since\` in this run" >&2; exit 1; }
# This job's own wait for a runner, from when it could start: its creation, once the jobs it needs are done.
queued=$(jq -r --arg n "$since" --arg me "${GITHUB_JOB:?GITHUB_JOB is required}" '
    ([.jobs[] | select(.name == $n) | .started_at | fromdate] | max) as $since
    | [.jobs[] | select(.name == $me and .name != $n) | (.started_at | fromdate) - ([(.created_at | fromdate), $since] | max)]
    | [max // 0, 0] | max' "$jobs_file")
elapsed=$(( ${BUDGET_NOW:-$(date -u +%s)} - $(date -u -d "$started" +%s) - queued ))
((queued < 30)) || echo "budget: ${queued} s waiting for a runner do not count"

if [[ $warm != true ]]; then
    echo "budget: ${elapsed} s since \`$since\` started; cold cache, the ${limit} s budget is not enforced"
    exit 0
fi
if ((elapsed > limit)); then
    echo "budget exceeded: ${elapsed} s since \`$since\` started, limit ${limit} s (warm cache)" >&2
    exit 1
fi
echo "budget: ${elapsed} s since \`$since\` started, within ${limit} s"
