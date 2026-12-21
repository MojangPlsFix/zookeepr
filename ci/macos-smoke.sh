#!/usr/bin/env bash
# The daemon steps of the macOS spike (.github/workflows/macos-spike.yml), on the `test-hooks` build in target/debug.
# Each runs on an instance of its own and leaves its logs in target/macos-smoke/<step>/.
#
#   refuse     the unported peer check refuses every client, and says so in core.log
#   daemon     autostart (detached), `core status`, `core stop`; the peer check is overridden by its test hook
#   terminal   as `daemon`, with a terminal that prints and exits
set -euo pipefail
cd "$(dirname "$0")/.."
step=${1:?refuse, daemon or terminal}
zk=$PWD/target/debug/zookeepr
logs=$PWD/target/macos-smoke/$step
# Short: a macOS socket path holds 103 bytes.
home=$(mktemp -d /tmp/zks.XXXXXX)
mkdir -p "$home/test" "$home/user" "$logs"

run() {
    env -i HOME="$home/user" PATH=/usr/bin:/bin SHELL=/bin/sh ZOOKEEPR_HOME="$home" "$zk" "$@"
}
die() { echo "macos-smoke $step: $*" >&2; exit 1; }

serve=
finish() {
    if [[ -n $serve ]]; then kill "$serve" 2>/dev/null || true; else run core stop >/dev/null 2>&1 || true; fi
    find "$home" -name '*.log*' -exec cp {} "$logs/" \;
    tail -n 60 "$logs"/*.log 2>/dev/null || true
    rm -rf "$home"
}
trap finish EXIT

# until_ok WHAT CMD...: runs CMD until it succeeds, for at most 10 s.
until_ok() {
    local what=$1
    shift
    for _ in $(seq 100); do
        if "$@"; then return; fi
        sleep 0.1
    done
    die "$what"
}

case $step in
refuse)
    # `exec`: the process id is the daemon's, not a subshell's.
    (exec env -i HOME="$home/user" PATH=/usr/bin:/bin SHELL=/bin/sh ZOOKEEPR_HOME="$home" "$zk" core serve) &
    serve=$!
    refused() {
        run core status | grep -q '"running":false' || die "a peer nobody identified was served"
        grep -rqs 'peer user check is not implemented' "$home" --include='*.log'
    }
    until_ok "no refusal in core.log" refused
    ;;
daemon | terminal)
    # The bootstrap file is how an autostarted `test-hooks` daemon gets a hook.
    printf '[env]\nZOOKEEPR_TEST_PEER_UID = "%s"\n' "$(id -u)" >"$home/test/bootstrap.toml"
    run terminal list
    run core status | tee "$logs/status.json" | grep -q '"running":true' || die "not running: $(cat "$logs/status.json")"
    if [[ $step == terminal ]]; then
        mkdir "$home/project"
        run project add --folder "$home/project"
        run terminal new --cwd "$home/project" -- sh -c 'echo spike-output; exit 0'
        exited() { run core status | grep -q '"live_terminals":0'; }
        until_ok "the terminal did not exit" exited
        run terminal list | tee "$logs/terminals.json"
        grep -q '"code":0' "$logs/terminals.json" || die "no exit code 0"
    fi
    run core stop
    run core status | grep -q '"running":false' || die "still running after the stop"
    ;;
*) die "unknown step" ;;
esac
echo "macos-smoke $step: ok"
