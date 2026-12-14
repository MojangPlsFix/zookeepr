#!/usr/bin/env bash
# M0.S3 Linux/WSLg measurement runner. Usage: ./measure.sh [config ...]
# Configs: wayland x11 soft (default), plus wayland-lvp x11-lvp wayland-dzn x11-dzn. Results: out/<config>.log (S3 lines)
# and out/<config>.stderr. Run sequentially on an otherwise idle machine.
# On WSL the app re-execs itself with VK_LOADER_DRIVERS_DISABLE='*dzn*' unless a loader driver
# filter is already set (so soft/-lvp keep theirs); S3_NO_REEXEC=1 keeps Dozen for a before run.
set -u
cd "$(dirname "$0")"
BIN=${BIN:-./target/release/s3-gpui}
WARM_RUNS=${WARM_RUNS:-10}
IDLE_SECS=${IDLE_SECS:-60}
BENCH_SECS=${BENCH_SECS:-10}
EGL_DIR=$PWD/.egl

[ -x "$BIN" ] || { echo "build first: cargo build --release" >&2; exit 1; }

# Environment per config, as `env` arguments.
config_env() {
  case $1 in
    wayland) echo "WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-wayland-0}" ;;
    x11) echo "WAYLAND_DISPLAY=" ;;
    # `just wslg-soft`: Vulkan loader off, Mesa software GL. libEGL is not installed system-wide on
    # this box, so the runner points glvnd at the copy fetch-egl.sh extracted into .egl/.
    soft) echo "WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-wayland-0} LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE=* LD_LIBRARY_PATH=$EGL_DIR/usr/lib64 __EGL_VENDOR_LIBRARY_DIRS=$EGL_DIR/usr/share/glvnd/egl_vendor.d" ;;
    # Diagnostic: only the lavapipe ICD, so the Dozen (D3D12) ICD is never loaded.
    wayland-lvp) echo "WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-wayland-0} VK_LOADER_DRIVERS_SELECT=*lvp*" ;;
    x11-lvp) echo "WAYLAND_DISPLAY= VK_LOADER_DRIVERS_SELECT=*lvp*" ;;
    # Diagnostic "before": keep the Dozen ICD (no re-exec), as GPUI 0.3.0 does by default on WSL.
    wayland-dzn) echo "WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-wayland-0} S3_NO_REEXEC=1" ;;
    x11-dzn) echo "WAYLAND_DISPLAY= S3_NO_REEXEC=1" ;;
    *) echo "unknown config $1" >&2; exit 2 ;;
  esac
}

run() { # config, args...
  local cfg=$1; shift
  # shellcheck disable=SC2046
  env $(config_env "$cfg") S3_LAUNCH_NS=$(( ${EPOCHREALTIME/./} * 1000 )) "$BIN" "$@"
}

first_frames() { # config, log, stderr
  echo "# first-frame: 1 cold + $WARM_RUNS warm" >> "$2"
  for i in $(seq 0 "$WARM_RUNS"); do
    run "$1" first-frame 2>>"$3" | grep -E '^S3 (env|first-frame|reexec)' | sed "s/^S3 /S3 run=$i /" >> "$2"
  done
}

bench() { # config, log, stderr
  echo "# bench: ${BENCH_SECS}s full redraw after 1s warm-up" >> "$2"
  run "$1" bench --secs "$BENCH_SECS" 2>>"$3" | grep -E '^S3 bench' >> "$2"
}

# TIMING_ONLY=1: only the load-sensitive first-frame and bench runs, into out/<config>-timing.log.
timing() {
  local cfg=$1 log=out/$1-timing.log err=out/$1-timing.stderr
  : > "$log"; : > "$err"
  echo "== $cfg (timing): $(config_env "$cfg")" | tee -a "$log"
  echo "# loadavg at start: $(cut -d' ' -f1-3 /proc/loadavg)" >> "$log"
  first_frames "$cfg" "$log" "$err"
  bench "$cfg" "$log" "$err"
  echo "# loadavg at end: $(cut -d' ' -f1-3 /proc/loadavg)" >> "$log"
  summarize "$log"
  grep '^S3 bench' "$log"
}

measure() {
  local cfg=$1 log=out/$1.log err=out/$1.stderr
  : > "$log"; : > "$err"
  echo "== $cfg: $(config_env "$cfg")" | tee -a "$log"
  echo "# loadavg at start: $(cut -d' ' -f1-3 /proc/loadavg)" >> "$log"
  first_frames "$cfg" "$log" "$err"
  echo "# B9 font fixture, windowed (assets/fonts/)" >> "$log"
  run "$cfg" fixture 2>>"$err" | grep -E '^S3 (fixture|reexec)' >> "$log"
  echo "# idle: 3 x ${IDLE_SECS}s, unfocused (focus thief window from a second process)" >> "$log"
  run "$cfg" idle --secs "$IDLE_SECS" > >(grep '^S3' >> "$log") 2>>"$err" &
  local idle=$!
  sleep 3
  run "$cfg" thief --secs $((IDLE_SECS * 3 + 30)) >/dev/null 2>>"$err" &
  local thief=$!
  wait "$idle"
  kill "$thief" 2>/dev/null; wait "$thief" 2>/dev/null
  bench "$cfg" "$log" "$err"
  echo "# tray: zero-window mode, ${IDLE_SECS}s idle" >> "$log"
  run "$cfg" tray --idle-secs "$IDLE_SECS" 2>>"$err" | grep -E '^S3 (tray|first-frame|smaps)' >> "$log"
  summarize "$log"
}

summarize() { # p95 of warm first-frame times, median re-exec cost
  awk 'BEGIN { n = 0; m = 0 }
       /^S3 run=/ && /first-frame/ && !/run=0 / {
         for (i = 1; i <= NF; i++) { split($i, kv, "="); if (kv[1] == "presented_ms") p[n] = kv[2]; if (kv[1] == "painted_ms") q[n] = kv[2] }
         n++ }
       /^S3 run=/ && / reexec / && !/run=0 / {
         for (i = 1; i <= NF; i++) { split($i, kv, "="); if (kv[1] == "added_ms") r[m] = kv[2] }
         m++ }
       function pct(a, n, pr,   i, j, t, r) { for (i = 0; i < n; i++) for (j = i + 1; j < n; j++) if (a[j] < a[i]) { t = a[i]; a[i] = a[j]; a[j] = t }
         r = int(pr / 100 * n + 0.999999); if (r < 1) r = 1; return a[r - 1] }
       END { if (n) printf "S3 summary warm_runs=%d first_frame_presented_p50_ms=%s p95_ms=%s painted_p95_ms=%s reexec_added_p50_ms=%s p95_ms=%s\n",
               n, pct(p, n, 50), pct(p, n, 95), pct(q, n, 95), m ? pct(r, m, 50) : "-", m ? pct(r, m, 95) : "-" }' "$1" | tee -a "$1"
}

mkdir -p out
configs=("$@")
[ ${#configs[@]} -eq 0 ] && configs=(wayland x11 soft)
for cfg in "${configs[@]}"; do
  if [ -n "${TIMING_ONLY:-}" ]; then timing "$cfg"; else measure "$cfg"; fi
done
