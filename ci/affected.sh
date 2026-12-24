#!/usr/bin/env bash
# What a change needs tested (`just test-affected`, the zk-verify skill): maps the files changed since BASE (default: the
# merge base with origin/main, plus uncommitted and untracked files) to the `just test-int` suites (ci/test-areas.txt), whether the e2e
# journeys and the UI suite are needed, and whether the change has Windows-specific code. CI still runs everything;
# this only picks the local runs before a push.
#
#   ci/affected.sh [BASE]          prints `int=<suites…>`, `tests=<test binaries…>`, `e2e=0|1`, `ui=0|1`, `windows=0|1`
set -euo pipefail
cd "$(dirname "$0")/.."

base=${1:-$(git merge-base HEAD origin/main 2>/dev/null || git rev-parse HEAD)}
mapfile -t files < <({ git diff --name-only "$base"; git ls-files --others --exclude-standard; } | sort -u)

declare -A int=() tests=()
e2e=0 ui=0 windows=0 all=0

for f in "${files[@]}"; do
    # A changed test target (a file directly under tests/) runs itself; `case` globs match `/`, hence the regex.
    if [[ $f =~ ^crates/[^/]+/tests/([^/]+)\.rs$ ]]; then
        name=${BASH_REMATCH[1]}
        case $name in
            e2e_*) e2e=1 ;;
            ui) ui=1 ;;
            *) tests[$name]=1 ;;
        esac
    fi
    case $f in
        crates/zookeepr-testkit/tests/journeys/*) e2e=1 ;;
        crates/zookeepr-app/tests/ui/*) ui=1 ;;
    esac
    case $f in
        # Everything talks over the protocol, the VT and the testkit: those run every suite.
        crates/zookeepr-proto/*|crates/zookeepr-vt/*|crates/ghostty-vt-sys/*|crates/zookeepr-testkit/src/*|Cargo.lock|Cargo.toml|crates/*/Cargo.toml|justfile|.config/nextest.toml)
            all=1 ;;
        crates/zookeepr/src/pty/*|crates/zookeepr/src/term/*|crates/zookeepr/src/env/*|crates/zookeepr/src/exec/*)
            int[pty]=1; int[INT-07]=1; e2e=1 ;;
        crates/zookeepr/src/ipc/*|crates/zookeepr/src/store/*|crates/zookeepr/src/layout/*|crates/zookeepr/src/log.rs|crates/zookeepr/src/main.rs|crates/zookeepr/src/lib.rs)
            int[core]=1; int[wsl]=1; int[ssh]=1; e2e=1 ;;
        crates/zookeepr/src/core/*)
            int[core]=1; int[cli]=1; e2e=1 ;;
        crates/zookeepr/src/git/*|crates/zookeepr/src/worktree/*|crates/zookeepr/src/model/*)
            int[git]=1; int[INT-05]=1; e2e=1 ;;
        crates/zookeepr/src/cli/*|crates/zookeepr/src/skill/*)
            int[cli]=1 ;;
        crates/zookeepr/src/agent/*|crates/zookeepr/src/status/*)
            int[agent]=1; e2e=1 ;;
        crates/zookeepr/src/usage/*)
            int[usage]=1 ;;
        crates/zookeepr/src/update/*)
            int[app]=1; e2e=1 ;;
        crates/zookeepr/src/*)
            all=1 ;;
        crates/zookeepr-app/src/*ssh*|crates/zookeepr-app/assets/ssh*)
            int[app]=1; int[ssh]=1; ui=1; e2e=1 ;;
        crates/zookeepr-app/src/wsl*|crates/zookeepr-app/src/conn/*)
            int[app]=1; int[wsl]=1; int[ssh]=1; ui=1; e2e=1 ;;
        crates/zookeepr-app/src/*)
            int[app]=1; ui=1; e2e=1 ;;
        assets/*|docs/ui/ui-spec.toml|docs/ui/goldens/*)
            ui=1 ;;
    esac
    # Windows-specific code: prove it natively (ci/win.sh), not only through the cross clippy.
    case $f in
        *windows*|*/win_*|*/wsl*|*conpty*|*/tray_sys/*|*/notify_sys/*|*/dozen.rs|crates/zookeepr/src/ipc/platform/*|crates/zookeepr-testkit/src/sys_windows*|crates/zookeepr-testkit/src/probe/*|dist/install.ps1|dist/tests/install_ps1.Tests.ps1)
            windows=1 ;;
    esac
done

if ((all)); then
    int=([all]=1); e2e=1; ui=1
fi
echo "int=${!int[*]}"
echo "tests=${!tests[*]}"
echo "e2e=$e2e"
echo "ui=$ui"
echo "windows=$windows"
