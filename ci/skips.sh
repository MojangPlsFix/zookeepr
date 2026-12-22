#!/usr/bin/env bash
# Runs a test command and then lists what it skipped for lack of a capability (testing/E2E.md §2.7): the tests append
# to ZOOKEEPR_TEST_SKIP_LOG (zookeepr_testkit::skip_without), since the runners hide a passing test's output.
#   ci/skips.sh <command> [args…]
set -euo pipefail
log=$(mktemp)
trap 'rm -f "$log"' EXIT
status=0
ZOOKEEPR_TEST_SKIP_LOG=$log "$@" || status=$?
if [[ -s $log ]]; then
    echo "not run for lack of a capability:" >&2
    LC_ALL=C sort -u "$log" >&2
fi
exit "$status"
