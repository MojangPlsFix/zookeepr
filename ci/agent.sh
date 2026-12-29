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
# Set by coding agents' shells; cargo then compiles without incremental compilation.
unset CI
export GHOSTTY_VT_LIB_DIR='$repo/target/ghostty-vt'
export RUSTC_WRAPPER='$repo/ci/rustc-slot.sh' ZK_RUSTC_INNER=\$(command -v sccache || true) ZK_RUSTC_SLOTS=14
export SCCACHE_BASEDIRS='$basedirs' SCCACHE_CACHE_SIZE=25G
export SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS=CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH
export NEXTEST_TEST_THREADS=10
# A test over a real sshd fails here and names ci/fetch-sshd.sh, instead of passing as skipped (testing/E2E.md §2.7).
export ZOOKEEPR_TEST_CAPS=sshd
export WIN_CLONE='C:\\dev\\zk-$slot' WIN_BARE='C:\\dev\\zk-$slot.git'
# aws-lc's C code goes through the cache too: a minute and a half of a new slot's first build. The mutation gate sets
# CARGO_INCREMENTAL, with which sccache refuses even C unless told otherwise.
[ -z "\$ZK_RUSTC_INNER" ] || export CC_x86_64_unknown_linux_gnu="\$ZK_RUSTC_INNER cc"
export SCCACHE_ALLOW_INCREMENTAL=1
# One sccache server for every slot, as a user service: started from a shell it dies with the agent's command that started
# it, in the middle of other agents' builds. It keeps the TMPDIR it starts with, so that is one no slot deletes.
mkdir -p '$root/.tmp/sccache'
if [ -n "\$ZK_RUSTC_INNER" ] && ! systemctl --user is-active --quiet zk-sccache 2>/dev/null; then
    "\$ZK_RUSTC_INNER" --stop-server >/dev/null 2>&1 || true
    systemd-run --user --quiet --collect --unit=zk-sccache -E SCCACHE_START_SERVER=1 -E SCCACHE_NO_DAEMON=1 \\
        -E SCCACHE_IDLE_TIMEOUT=0 -E TMPDIR='$root/.tmp/sccache' -E SCCACHE_BASEDIRS -E SCCACHE_CACHE_SIZE \\
        -E SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS "\$ZK_RUSTC_INNER" >/dev/null 2>&1 || true
fi
export TMPDIR='$root/.tmp/$slot' SCCACHE_IDLE_TIMEOUT=0
mkdir -p "\$TMPDIR"
# What earlier builds of this slot left behind.
[ ! -f ci/target-prune.py ] || python3 ci/target-prune.py || true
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
