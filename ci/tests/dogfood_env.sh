#!/usr/bin/env bash
# AC-ENV-22 (docs/dogfooding.md): a `just` recipe run inside a zookeepr terminal gets none of that terminal's instance
# variables, and its bin dir leaves PATH wherever it stands while every other entry keeps its place.
#   bash ci/tests/dogfood_env.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
just=$(command -v just)
fail=0
bad() { echo "dogfood_env: FAIL: $*" >&2; fail=1; }

bin=/zk/core/0.1.0-abcd1234
out=$(env ZOOKEEPR_SOCKET=/zk/run/core.sock ZOOKEEPR_TERMINAL_ID=t_00000001 ZOOKEEPR_ENV=native ZOOKEEPR_BIN_DIR=$bin \
    ZOOKEEPR_HOME=/dev/home PATH="$bin:$bin:/usr/bin:$bin:$bin-old:/bin:$bin" "$just" --command /usr/bin/env)
for var in ZOOKEEPR_SOCKET ZOOKEEPR_TERMINAL_ID ZOOKEEPR_ENV ZOOKEEPR_BIN_DIR; do
    ! grep -q "^$var=" <<<"$out" || bad "$var reached the recipe"
done
grep -qx 'ZOOKEEPR_HOME=/dev/home' <<<"$out" || bad "ZOOKEEPR_HOME (a dev home) did not reach the recipe"
path=$(sed -n 's/^PATH=//p' <<<"$out")
[[ $path == "/usr/bin:$bin-old:/bin" ]] || bad "PATH is $path"

# Outside a terminal, PATH is left as it is.
out=$(env -u ZOOKEEPR_BIN_DIR PATH="/usr/bin:/bin" "$just" --command /usr/bin/env)
[[ $(sed -n 's/^PATH=//p' <<<"$out") == /usr/bin:/bin ]] || bad "PATH changed outside a terminal"

((fail == 0)) && echo "dogfood_env: ok"
exit "$fail"
