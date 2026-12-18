#!/usr/bin/env bash
# RUSTC_WRAPPER for parallel agent slots (ci/agent.sh env): at most ZK_RUSTC_SLOTS rustc processes run at once on
# this machine, across every slot, mutation scratch tree and build. Each agent's own CARGO_BUILD_JOBS can't see the
# others; six agents with mutants and UI builds drove a 16-core box to load ~65. A slot is a kernel flock, released
# when the compiler exits however it ends. The compile itself goes through ZK_RUSTC_INNER (sccache) when set.
#
#   cargo calls: ci/rustc-slot.sh <rustc> <args…>
set -uo pipefail
dir=${XDG_RUNTIME_DIR:-/tmp}/zk-rustc-slots
slots=${ZK_RUSTC_SLOTS:-14}
mkdir -p "$dir"

# sccache refuses incremental compiles (the mutation gate sets CARGO_INCREMENTAL=1): those run rustc directly.
incremental=false
[[ ${CARGO_INCREMENTAL:-0} == 1 ]] && incremental=true
for arg in "$@"; do [[ $arg == incremental=* ]] && incremental=true; done

run() {
    if [[ -n ${ZK_RUSTC_INNER:-} && $incremental == false ]]; then exec "$ZK_RUSTC_INNER" "$@"; fi
    exec "$@"
}

# Version and target queries are cheap and cargo issues them up front: never queue those.
for arg in "$@"; do
    case $arg in -vV|--version|--print*) run "$@" ;; esac
done

while :; do
    for ((i = 1; i <= slots; i++)); do
        exec {fd}>"$dir/$i"
        # The child inherits the descriptor, so the lock is held until the compiler exits.
        if flock -n "$fd"; then run "$@"; fi
        exec {fd}>&-
    done
    sleep 0.1
done
