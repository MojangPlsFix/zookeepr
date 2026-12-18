#!/usr/bin/env bash
# Bundle for the int-* and e2e-* jobs (ROADMAP M1.B1, PLAN §CI matrix): the nextest archive of every workspace test
# binary built with the `test-hooks` features, plus target/e2e/bin/ (what `just e2e-build` produced).
#   ci/nextest-archive.sh <out-dir>    writes <out-dir>/test-bins.tar.zst, <out-dir>/e2e-bin.tar and (Windows) <out-dir>/debug-sidecars.tar
# `ci/run-archived.sh` unpacks and runs it. Run `just e2e-build` first.
set -euo pipefail
cd "$(dirname "$0")/.."

out=${1:?usage: ci/nextest-archive.sh <out-dir>}
[[ -d target/e2e/bin ]] || { echo "nextest-archive: target/e2e/bin is missing: run \`just e2e-build\`" >&2; exit 1; }
mkdir -p "$out"
cargo nextest archive --locked --workspace --features zookeepr/test-hooks,zookeepr-testkit/test-hooks,zookeepr-app/int-tests \
    --archive-file "$out/test-bins.tar.zst"
tar -C target/e2e -cf "$out/e2e-bin.tar" bin
# Windows: the sidecars the build left beside the binaries, target/debug/ghostty-vt.dll and target/debug/conpty/ (the app
# launcher copies them into its versioned core directory), so the extracted tree needs them where the build put them.
shopt -s nullglob
sidecars=(target/debug/*.dll)
[[ ! -d target/debug/conpty ]] || sidecars+=(target/debug/conpty)
if ((${#sidecars[@]})); then tar -cf "$out/debug-sidecars.tar" "${sidecars[@]}"; fi
ls -l "$out"
