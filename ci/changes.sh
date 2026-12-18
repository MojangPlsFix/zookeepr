#!/usr/bin/env bash
# Does a pull request need ci.yml's build and test jobs? (the `changes` job; `ci-passed` accepts their skips only
# when this says no). The answer is no only for a documentation-only change:
#   every changed file is a `*.md` outside crates/ (include_str! sources, test data) and licenses/ (embedded notices),
#   other than docs/ROADMAP.md (the UI suite reads it), and QUARANTINE.toml has no entry (the quarantine cap needs
#   linux's test bundle).
# deny, test-policy and the mutants jobs run on every change; they read docs (coverage lints, ci-lint, mutants scope).
#
#   ci/changes.sh <base> <head>    prints `code=true|false` (also appended to $GITHUB_OUTPUT when set)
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

if [[ ${1:-} == --selftest ]]; then
    bad=0
    expect() { # expect <true|false> <files…>
        local want=$1 got=true
        shift
        if printf '%s\n' "$@" | docs_only; then got=false; fi
        if [[ $got != "$want" ]]; then echo "changes: selftest: code=$got for [$*], want $want" >&2; bad=1; fi
    }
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
code=true
# --no-renames lists both sides of a move, so code moved to a docs path still counts as code.
if git diff --no-renames --name-only "$base" "$head" | docs_only; then
    entries=$(python3 ci/quarantine.py has-entries)
    if [[ $entries == entries=0 ]]; then code=false; fi
fi
echo "code=$code"
if [[ -n ${GITHUB_OUTPUT:-} ]]; then echo "code=$code" >>"$GITHUB_OUTPUT"; fi
