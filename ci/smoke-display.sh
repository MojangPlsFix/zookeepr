#!/usr/bin/env bash
# `zookeepr-app --smoke` under Xvfb (X11) and under weston (Wayland) nested in that Xvfb, M5.B4 / AC-BUILD-12; no GPU
# and no physical display. Each run must exit 0 and report the display server it was given. Needs Xvfb, weston and a
# Vulkan driver (lavapipe): the smoke jobs install ci/smoke-display-packages.txt. Starts and stops only its own servers.
#   ci/smoke-display.sh <path/to/zookeepr-app>
set -euo pipefail
app=${1:?usage: ci/smoke-display.sh <path/to/zookeepr-app>}
app=$(realpath "$app")

run=$(mktemp -d)
chmod 0700 "$run"
pids=()
cleanup() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$run"
}
trap cleanup EXIT

# The smoke's own deadline is 60 s; this one only catches a hang before the app's watchdog starts.
smoke() {
    local server=$1 out
    shift
    echo "== zookeepr-app --smoke on $server"
    if ! out=$(env "$@" timeout 120 "$app" --smoke 2>&1); then
        echo "$out" >&2
        echo "smoke-display: zookeepr-app --smoke failed on $server" >&2
        return 1
    fi
    echo "$out"
    if ! grep -q "smoke ok (.*, $server)" <<<"$out"; then
        echo "smoke-display: the smoke did not run on $server" >&2
        return 1
    fi
}

# Waits up to 30 s for `test` to pass while the server `pid` lives; prints its log otherwise.
started() {
    local what=$1 pid=$2 log=$3
    shift 3
    for _ in $(seq 300); do
        "$@" && return 0
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
    done
    cat "$log" >&2
    echo "smoke-display: $what did not start" >&2
    return 1
}

# X11: Xvfb picks a free display and writes its number to fd 3.
Xvfb -displayfd 3 -screen 0 1280x800x24 -nolisten tcp 3>"$run/display" >"$run/xvfb.log" 2>&1 &
pids+=($!)
started Xvfb "$!" "$run/xvfb.log" test -s "$run/display"
smoke X11 -u WAYLAND_DISPLAY DISPLAY=":$(tr -d '[:space:]' <"$run/display")" XDG_RUNTIME_DIR="$run"

# Wayland: weston (pixman renderer, no GPU) on a private socket, nested in the same Xvfb. Its headless backend offers
# no wl_seat (no input devices), which GPUI requires; the x11 backend provides the seat and stays just as headless.
XDG_RUNTIME_DIR="$run" DISPLAY=":$(tr -d '[:space:]' <"$run/display")" weston --backend=x11-backend.so --use-pixman \
    --socket=zk-smoke --idle-time=0 --width=1280 --height=800 >"$run/weston.log" 2>&1 &
pids+=($!)
started weston "$!" "$run/weston.log" test -S "$run/zk-smoke"
smoke Wayland -u DISPLAY WAYLAND_DISPLAY=zk-smoke XDG_RUNTIME_DIR="$run"
