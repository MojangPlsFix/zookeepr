#!/usr/bin/env bash
# Whether a run of a scheduled workflow has anything to test: prints `run=false` for a scheduled run whose commit a green
# run of the same workflow already covered, `run=true` otherwise, for $GITHUB_OUTPUT. A run started by hand always runs.
# (On 2026-12-25 both nightlies tested a commit they had tested the day before, for an hour on every hosted runner.)
#   ci/scheduled-run.sh WORKFLOW.yml     needs GH_TOKEN (`actions: read`), GITHUB_REPOSITORY, GITHUB_SHA, GITHUB_EVENT_NAME
# A run that ended here is green itself, which is right: it stands for the one it found.
set -euo pipefail
workflow=${1:?workflow file}
run=true
if [[ $GITHUB_EVENT_NAME == schedule ]]; then
    # Without an answer from GitHub the tests run.
    green=$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/$workflow/runs?head_sha=$GITHUB_SHA&status=success&per_page=1" \
        --jq '.workflow_runs[0].html_url // empty') || green=
    if [[ -n $green ]]; then
        run=false
        echo "scheduled-run: $GITHUB_SHA is already green in $green" >&2
    fi
fi
echo "run=$run"
