#!/usr/bin/env bash
# The verdict of ci.yml's last job over every other one: NEEDS is its `toJSON(needs)`, GATES the `job=output` pairs that
# say which output of `changes` lets a job run. A job passes when it succeeded, or when it was skipped and its output
# is `false`. Anything else fails: also a skip while `changes` itself failed and has no outputs.
#   ci/ci-passed.sh              the verdict
#   ci/ci-passed.sh --selftest   on canned results
set -euo pipefail

if [[ ${1:-} == --selftest ]]; then
    bad=0
    expect() { # expect pass|fail WHAT NEEDS
        local got=fail
        if NEEDS=$3 GATES="linux=code release=full
            e2e-wsl=wsl" bash "$0" >/dev/null 2>&1; then got=pass; fi
        if [[ $got != "$1" ]]; then echo "ci-passed: selftest: $2: $got, want $1" >&2; bad=1; fi
    }
    changes() { printf '"changes": {"result": "%s", "outputs": {%s}}' "$1" "$2"; }
    all='"code": "true", "full": "true", "wsl": "true"'
    draft='"code": "true", "full": "false", "wsl": "false"'
    ok='"linux": {"result": "success"}, "release": {"result": "success"}, "e2e-wsl": {"result": "success"}'
    skip='"linux": {"result": "success"}, "release": {"result": "skipped"}, "e2e-wsl": {"result": "skipped"}'
    expect pass "all succeeded" "{$(changes success "$all"), $ok}"
    expect pass "a draft's skips" "{$(changes success "$draft"), $skip}"
    expect fail "skips of a full run" "{$(changes success "$all"), $skip}"
    expect fail "skips without outputs" "{$(changes failure ""), $skip}"
    expect fail "a failure where a skip would do" "{$(changes success "$draft"), ${skip/skipped/failure}}"
    expect fail "a cancelled job" "{$(changes success "$draft"), ${skip/skipped/cancelled}}"
    expect fail "a skipped job without a gate" "{$(changes success "$draft"), $skip, \"deny\": {\"result\": \"skipped\"}}"
    ((bad)) || echo "ci-passed: selftest ok"
    exit "$bad"
fi

jq -r '.changes.outputs | to_entries[] | "\(.key)=\(.value)"' <<<"$NEEDS"
status=0
while IFS=$'\t' read -r job result; do
    verdict=ok
    if [[ $result != success ]]; then
        verdict=FAIL
        for gate in $GATES; do
            [[ $gate == "$job="* ]] || continue
            allowed=$(jq -r --arg o "${gate#*=}" '.changes.outputs[$o] // "unknown"' <<<"$NEEDS")
            if [[ $result == skipped && $allowed == false ]]; then verdict="not needed"; fi
        done
    fi
    printf '%-20s %-10s %s\n' "$job" "$result" "$verdict"
    if [[ $verdict == FAIL ]]; then
        echo "ci-passed: $job is $result" >&2
        status=1
    fi
done < <(jq -r 'to_entries[] | "\(.key)\t\(.value.result)"' <<<"$NEEDS")
exit "$status"
