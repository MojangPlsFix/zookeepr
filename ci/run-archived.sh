#!/usr/bin/env bash
# Runs a justfile recipe against the bundle of ci/nextest-archive.sh instead of building (ROADMAP M1.B1):
#   ci/run-archived.sh <bundle-dir> <recipe> [args…]     e.g.  ci/run-archived.sh test-bins test-int --partition hash:1/2
# The archive is extracted over ./target (the baked `env!("CARGO_BIN_EXE_*")` paths of the test binaries point there),
# target/e2e/bin/ (and on Windows target/debug sidecars) is restored, and `ZOOKEEPR_NEXTEST_ARCHIVE` makes `just test-int` / `just e2e` consume the archive.
set -euo pipefail
cd "$(dirname "$0")/.."

bundle=${1:?usage: ci/run-archived.sh <bundle-dir> <recipe> [args…]}
shift
[[ -f $bundle/test-bins.tar.zst && -f $bundle/e2e-bin.tar ]] || { echo "run-archived: $bundle has no test bundle" >&2; exit 1; }
mkdir -p target/e2e
tar -C target/e2e -xf "$bundle/e2e-bin.tar"
if [[ -f $bundle/debug-sidecars.tar ]]; then tar -xf "$bundle/debug-sidecars.tar"; fi
export ZOOKEEPR_NEXTEST_ARCHIVE=$bundle/test-bins.tar.zst
exec just "$@"
