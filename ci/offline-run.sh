#!/usr/bin/env bash
# `offline-guard` of e2e-nightly.yml (ROADMAP M2.B1, testing/E2E.md §5.1): runs one ci/nightly-run.sh invocation with
# no network at all, which proves the fixture transport and the `gh` fake cover every call the suites make.
#   ci/offline-run.sh <ci/nightly-run.sh arguments…>
# The job's container needs CAP_SYS_ADMIN and CAP_NET_ADMIN (and no seccomp filter) for `unshare --net` and the
# loopback: the command gets a fresh network namespace holding only `lo`, as under `docker run --network none`; the
# steps before it (checkout, packages, artifact download) keep the job's network. The suites run as `zk` (ci/as-user.sh).
set -euo pipefail
cd "$(dirname "$0")/.."

(($#)) || { echo "usage: ci/offline-run.sh <ci/nightly-run.sh arguments…>" >&2; exit 64; }
exec unshare --net -- bash -c '
    set -euo pipefail
    ip link set lo up
    if ip -o link show | grep -qv " lo:"; then echo "offline-run: an interface besides lo exists" >&2; exit 1; fi
    if curl --silent --max-time 5 --output /dev/null https://github.com; then
        echo "offline-run: github.com is reachable" >&2
        exit 1
    fi
    echo "offline-run: no network (loopback only)"
    exec ci/as-user.sh zk ci/nightly-run.sh "$@"
' offline-run "$@"
