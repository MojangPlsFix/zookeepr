#!/usr/bin/env bash
# ci/budget.sh against saved jobs-API responses: what counts towards a job chain's budget (testing/E2E.md §1.3).
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0

# case_ NAME JOB CREATED STARTED NOW WARM EXPECTED-EXIT EXPECTED-TEXT; `linux` starts at 10:00:00, times are HH:MM:SS.
case_() {
    jq -n --arg job "$2" --arg created "2026-12-21T$3Z" --arg started "2026-12-21T$4Z" '{jobs: [
        {name: "linux", created_at: "2026-12-21T09:59:00Z", started_at: "2026-12-21T10:00:00Z"},
        {name: $job, created_at: $created, started_at: $started}]}' >"$work/jobs.json"
    local rc=0 out
    out=$(GITHUB_JOB=$2 BUDGET_JOBS_FILE=$work/jobs.json BUDGET_NOW=$(date -u -d "2026-12-21T$5Z" +%s) \
        ci/budget.sh linux 600 "$6" 2>&1) || rc=$?
    [[ $rc == "$7" && $out == *"$8"* ]] || { echo "budget: $1: exit $rc, expected $7 and '$8': $out" >&2; fail=1; }
}

case_ "in budget" int-e2e-linux 10:05:00 10:05:02 10:08:00 true 0 "478 s since"
case_ "over budget" int-e2e-linux 10:05:00 10:05:00 10:10:01 true 1 "budget exceeded: 601 s"
# Run 50908339387: 688 s on the clock, 210 of them waiting for a runner.
case_ "the wait for a runner" int-e2e-linux 10:05:08 10:08:38 10:11:28 true 0 "478 s since"
case_ "slow in spite of a wait" int-e2e-linux 10:05:00 10:08:00 10:13:01 true 1 "budget exceeded: 601 s"
case_ "a sibling created before linux started" lint-linux 09:59:00 10:01:00 10:04:00 true 0 "180 s since"
case_ "the build job itself" linux 09:59:00 10:00:00 10:10:01 true 1 "budget exceeded: 601 s"
case_ "cold cache" int-e2e-linux 10:05:00 10:05:00 10:20:00 false 0 "not enforced"

((fail)) || echo "budget: ok"
exit "$fail"
