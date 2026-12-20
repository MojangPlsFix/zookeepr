#!/usr/bin/env bash
# The run-level PTY holder audit of `just test-unit`, `just test-int` and `just e2e`
# (crates/zookeepr-testkit/src/bin/zk-holder-audit.rs), run from the checkout:
#   mark=$(ci/holder-audit.sh mark)    before the tests
#   ci/holder-audit.sh check "$mark"   after them, also when they failed: lists and kills the PTY holders of this run
#                                      that outlived their test homes, and fails then.
set -euo pipefail
exe=""
[[ ${OS:-} == Windows_NT ]] && exe=.exe
tgt=${CARGO_TARGET_DIR:-target}
bin=${ZOOKEEPR_TEST_BIN_DIR:-$tgt/e2e/bin}/zk-holder-audit$exe
[[ -x $bin ]] || bin=$tgt/debug/zk-holder-audit$exe
case ${1:-} in
    mark) "$bin" --mark ;;
    check) "$bin" --since "${2:?usage: ci/holder-audit.sh check <mark>}" ;;
    *) echo "usage: ci/holder-audit.sh mark | check <mark>" >&2; exit 2 ;;
esac
