#!/usr/bin/env bash
# Parallel agent slots (the zk-parallel-agents skill): each agent works in its own git worktree with its own target/,
# so no agent builds against a peer's half-written edit or waits on another build's cargo lock. Compiled
# dependencies are shared through sccache; the worktree paths are fixed slots so sccache's base dirs never change.
#
#   ci/agent.sh new SLOT [BASE]   worktree ../zk-wt/SLOT on branch agent/SLOT from BASE (default HEAD), git hooks on
#   ci/agent.sh env SLOT          print the exports an agent in SLOT runs with (`eval "$(ci/agent.sh env s1)"`)
#   ci/agent.sh done SLOT         delete the worktree, its target/ and the slot's Windows clone (the branch stays
#                                 until merged; `git branch -D agent/SLOT` after the merge)
#   ci/agent.sh list              slots in use, their branch, size and changed files
# Slots: s1..s12. TMPDIR lives beside the worktrees, not in one: tests that create git repos under TMPDIR must not
# find the worktree's repository above them.
set -euo pipefail
# The main checkout (always listed first), also when this runs inside a slot.
repo=$(git -C "$(dirname "$0")/.." worktree list --porcelain | sed -n '1s/^worktree //p')
root=$(dirname "$repo")/zk-wt
slots=(s1 s2 s3 s4 s5 s6 s7 s8 s9 s10 s11 s12)

slot_ok() { [[ " ${slots[*]} " == *" $1 "* ]] || { echo "agent: slot must be one of ${slots[*]}" >&2; exit 64; }; }

case ${1:-} in
new)
    slot=${2:?slot}; slot_ok "$slot"
    wt=$root/$slot
    [[ ! -e $wt ]] || { echo "agent: $wt exists: ci/agent.sh done $slot first" >&2; exit 1; }
    mkdir -p "$root"
    git -C "$repo" worktree add --quiet -B "agent/$slot" "$wt" "${3:-HEAD}"
    # What `just fetch` downloaded: the Windows check of the pre-push hook builds against it.
    if [[ -d $repo/third_party ]]; then
        rsync -a --exclude /zig-cache "$repo/third_party/" "$wt/third_party/"
    fi
    # The hooks of docs/RULES.md (the setting is shared by every worktree; each runs its own .githooks/).
    git -C "$wt" config --get core.hooksPath >/dev/null || git -C "$wt" config --local core.hooksPath .githooks
    echo "agent: $wt on agent/$slot at $(git -C "$wt" rev-parse --short HEAD)"
    ;;
env)
    slot=${2:?slot}; slot_ok "$slot"
    basedirs=$repo
    for s in "${slots[@]}"; do basedirs+=:$root/$s; done
    cat <<EOF
cd '$root/$slot'
. "\$HOME/.cargo/env"
unset CARGO_TARGET_DIR
export GHOSTTY_VT_LIB_DIR='$repo/target/ghostty-vt'
export RUSTC_WRAPPER='$repo/ci/rustc-slot.sh' ZK_RUSTC_INNER=\$(command -v sccache || true) ZK_RUSTC_SLOTS=14
export SCCACHE_BASEDIRS='$basedirs' SCCACHE_CACHE_SIZE=25G
export SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS=CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH
export CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=6
export WIN_CLONE='C:\\dev\\zk-$slot' WIN_BARE='C:\\dev\\zk-$slot.git'
# The shared sccache server keeps the TMPDIR of whoever starts it: start it from a directory no slot deletes, and
# never let it idle out (a compile in a slot would restart it with the TMPDIR of that slot, which done deletes).
mkdir -p '$root/.tmp/sccache' && SCCACHE_IDLE_TIMEOUT=0 TMPDIR='$root/.tmp/sccache' "\${ZK_RUSTC_INNER:-true}" --start-server >/dev/null 2>&1 || true
export TMPDIR='$root/.tmp/$slot' SCCACHE_IDLE_TIMEOUT=0
mkdir -p "\$TMPDIR"
EOF
    ;;
done)
    slot=${2:?slot}; slot_ok "$slot"
    wt=$root/$slot
    if [[ -d $wt ]]; then
        rm -rf "$wt/target"
        git -C "$repo" worktree remove --force "$wt"
    fi
    git -C "$repo" worktree prune
    rm -rf "/mnt/c/dev/zk-$slot" "/mnt/c/dev/zk-$slot.git" "$root/.tmp/$slot"
    # A shared sccache server may have been started from this slot's env: keep its TMPDIR existing (empty).
    mkdir -p "$root/.tmp/$slot"
    echo "agent: slot $slot freed (branch agent/$slot kept)"
    ;;
list)
    for s in "${slots[@]}"; do
        wt=$root/$s
        [[ -d $wt ]] || continue
        printf '%s  %s  %s  %s files changed\n' "$s" "$(git -C "$wt" branch --show-current)" \
            "$(du -sh "$wt" 2>/dev/null | cut -f1)" "$(git -C "$wt" status --porcelain | wc -l)"
    done
    ;;
*) echo "usage: $0 new SLOT [BASE] | env SLOT | done SLOT | list" >&2; exit 64 ;;
esac
