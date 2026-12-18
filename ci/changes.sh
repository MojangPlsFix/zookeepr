#!/usr/bin/env bash
# Does a pull request need ci.yml's build and test jobs? (the `changes` job; `ci-passed` accepts their skips only
# when this says no). The answer is no only for a documentation-only change:
#   every changed file is a `*.md` outside crates/ (include_str! sources, test data) and licenses/ (embedded notices),
#   other than docs/ROADMAP.md (the UI suite reads it), and QUARANTINE.toml has no entry (the quarantine cap needs
#   linux's test bundle).
# deny, test-policy and the mutants jobs run on every change; they read docs (coverage lints, ci-lint, mutants scope).
# `wsl` says whether it also needs `e2e-wsl` (the WSL1 journeys on windows-2025, DECISIONS 2026-12-17): some changed
# file is WSL-relevant code (wsl_relevant below: what runs in or talks to a distro, the WSL tests and their CI).
#
#   ci/changes.sh <base> <head>    prints `code=true|false` and `wsl=true|false` (also appended to $GITHUB_OUTPUT)
#   ci/changes.sh --selftest       the classification on canned file lists
set -euo pipefail
cd "$(dirname "$0")/.."

# Reads file names on stdin; succeeds when every one is documentation (an empty list is not).
docs_only() {
    local f n=0
    while IFS= read -r f; do
        [[ -z $f ]] && continue
        n=$((n + 1))
        case $f in
        crates/* | licenses/* | docs/ROADMAP.md) return 1 ;;
        *.md) ;;
        *) return 1 ;;
        esac
    done
    ((n > 0))
}

# Reads file names on stdin; succeeds when one of them is WSL-relevant: the app's WSL discovery, deploy and
# connections, the daemon's IPC (bridge, keeper, launch), environment, layout and boot code, the protocol, the
# dependency graph, the WSL tests and their CI.
wsl_relevant() {
    local f
    while IFS= read -r f; do
        case $f in
        crates/zookeepr-app/src/wsl* | crates/zookeepr-app/src/conn/* | crates/zookeepr-app/src/vm/deploy.rs | \
            crates/zookeepr-app/src/vm/conn_state* | crates/zookeepr-app/src/vm/upgrade.rs | \
            crates/zookeepr-app/src/e2e_control* | crates/zookeepr-app/src/vm/e2e_control* | \
            crates/zookeepr-app/tests/int_wsl_deploy.rs | \
            crates/zookeepr/src/ipc/* | crates/zookeepr/src/env/* | crates/zookeepr/src/layout/* | \
            crates/zookeepr/src/core/keeper.rs | crates/zookeepr/src/core/idle.rs | crates/zookeepr/src/core/boot.rs | \
            crates/zookeepr/src/core/startup* | crates/zookeepr/src/core/restart* | crates/zookeepr/src/resume/* | \
            crates/zookeepr-proto/* | crates/zookeepr-testkit/src/wsl* | crates/zookeepr-testkit/tests/e2e_wsl* | \
            crates/zookeepr-testkit/tests/wsl/* | Cargo.lock | ci/wsl/* | ci/changes.sh | justfile | \
            .github/workflows/ci.yml | .github/workflows/e2e-nightly.yml)
            return 0 ;;
        esac
    done
    return 1
}

if [[ ${1:-} == --selftest ]]; then
    bad=0
    expect() { # expect <true|false> <files…>
        local want=$1 got=true
        shift
        if printf '%s\n' "$@" | docs_only; then got=false; fi
        if [[ $got != "$want" ]]; then echo "changes: selftest: code=$got for [$*], want $want" >&2; bad=1; fi
    }
    expect_wsl() { # expect_wsl <true|false> <files…>
        local want=$1 got=false
        shift
        if printf '%s\n' "$@" | wsl_relevant; then got=true; fi
        if [[ $got != "$want" ]]; then echo "changes: selftest: wsl=$got for [$*], want $want" >&2; bad=1; fi
    }
    expect_wsl true crates/zookeepr-app/src/wsl_deploy.rs
    expect_wsl true docs/PLAN.md crates/zookeepr/src/ipc/keepalive.rs
    expect_wsl true crates/zookeepr-testkit/tests/wsl/e2e_20.rs
    expect_wsl true ci/wsl/setup.ps1
    expect_wsl false crates/zookeepr-app/src/ui/tabs.rs crates/zookeepr/src/git/status.rs docs/testing/E2E.md
    expect_wsl false
    expect false README.md docs/PLAN.md docs/testing/E2E.md CHANGELOG.md
    expect true docs/PLAN.md crates/zookeepr/src/skill/SKILL.md
    expect true docs/ROADMAP.md
    expect true licenses/symbols-nerd-font/NOTICE.md
    expect true docs/ui/ui-spec.toml
    expect true docs/PLAN.md .github/workflows/ci.yml
    expect true
    [[ $bad -eq 0 ]] && echo "changes: selftest ok"
    exit "$bad"
fi

base=${1:?usage: ci/changes.sh <base> <head> | ci/changes.sh --selftest}
head=${2:?usage: ci/changes.sh <base> <head> | ci/changes.sh --selftest}
code=true wsl=false
# --no-renames lists both sides of a move, so code moved to a docs path still counts as code.
files=$(git diff --no-renames --name-only "$base" "$head")
if docs_only <<<"$files"; then
    entries=$(python3 ci/quarantine.py has-entries)
    if [[ $entries == entries=0 ]]; then code=false; fi
fi
if [[ $code == true ]] && wsl_relevant <<<"$files"; then wsl=true; fi
echo "code=$code"
echo "wsl=$wsl"
if [[ -n ${GITHUB_OUTPUT:-} ]]; then printf 'code=%s\nwsl=%s\n' "$code" "$wsl" >>"$GITHUB_OUTPUT"; fi
