#!/usr/bin/env bash
# Bundle for the int-* and e2e-* jobs (ROADMAP M1.B1, PLAN §CI matrix): the nextest archive of every workspace test
# binary built with the `test-hooks` features, plus target/e2e/bin/ (what `just e2e-build` produced).
#   ci/nextest-archive.sh <out-dir>    writes <out-dir>/test-bins.tar.zst and <out-dir>/e2e-bin.tar
# `ci/run-archived.sh` unpacks and runs it. Run `just e2e-build` first.
set -euo pipefail
cd "$(dirname "$0")/.."

out=${1:?usage: ci/nextest-archive.sh <out-dir>}
[[ -d target/e2e/bin ]] || { echo "nextest-archive: target/e2e/bin is missing: run \`just e2e-build\`" >&2; exit 1; }
mkdir -p "$out"
cargo nextest archive --locked --workspace --features zookeepr/test-hooks,zookeepr-testkit/test-hooks \
    --archive-file "$out/test-bins.tar.zst"
tar -C target/e2e -cf "$out/e2e-bin.tar" bin
ls -l "$out"
