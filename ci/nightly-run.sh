#!/usr/bin/env bash
# One test run of e2e-nightly.yml (ROADMAP M2.B1, testing/E2E.md §5.1, §5.6): a justfile recipe over the `test-bins`
# bundle (ci/run-archived.sh) with the quarantine split, keeping the run's JUnit report as junit/<label>.xml.
#   ci/nightly-run.sh [--quarantined] [--filter EXPR] <label> <recipe> [args…]
# ZOOKEEPR_QUARANTINE holds the filterset of the quarantined tests (`python3 ci/quarantine.py expr`, the `plan` job).
# The gating run leaves them out. `--quarantined` runs only them, as the separate non-gating step of the same job: it
# always exits 0 and its JUnit report (junit/<label>-quarantined.xml) carries the result into e2e-report.md.
# `--filter` narrows the selection further (a job's own subset, e.g. the git suites of `git-matrix`).
# Needs NEXTEST_PROFILE=ci (.config/nextest.toml writes target/nextest/ci/junit.xml).
set -euo pipefail
cd "$(dirname "$0")/.."

quarantined=0 filter=""
while (($#)); do
    case $1 in
    --quarantined) quarantined=1; shift ;;
    --filter) filter=$2; shift 2 ;;
    *) break ;;
    esac
done
label=${1:?usage: ci/nightly-run.sh [--quarantined] [--filter EXPR] <label> <recipe> [args…]}
shift
[[ ${NEXTEST_PROFILE:-} == ci ]] || { echo "nightly-run: NEXTEST_PROFILE must be ci (the JUnit report)" >&2; exit 2; }
q=${ZOOKEEPR_QUARANTINE:-}

if ((quarantined)); then
    if [[ -z $q ]]; then
        echo "nightly-run: no quarantined test"
        exit 0
    fi
    sel="($q)"
    label+=-quarantined
else
    sel=${q:+"!($q)"}
fi
[[ -z $filter ]] || sel=${sel:+"$sel & "}"($filter)"

junit=target/nextest/ci/junit.xml
rm -f "$junit"
mkdir -p junit
status=0
ZOOKEEPR_TEST_FILTER=$sel ci/run-archived.sh test-bins "$@" || status=$?
if [[ -f $junit ]]; then
    cp "$junit" "junit/$label.xml"
else
    echo "nightly-run: $label wrote no JUnit report" >&2
fi
if ((quarantined)); then
    echo "nightly-run: quarantined run exited $status (non-gating)"
    exit 0
fi
exit "$status"
