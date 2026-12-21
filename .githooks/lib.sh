# Sourced by the git hooks of this directory (docs/RULES.md). Git runs a hook at the top of the worktree it acts on.
# shellcheck shell=bash

hook=$(basename "$0")
if [[ ${SKIP_ZK_HOOKS:-} == 1 ]]; then
    echo "zk-hooks: SKIP_ZK_HOOKS=1, $hook skipped (CI still runs every check)" >&2
    exit 0
fi

# Dogfooding (docs/dogfooding.md): inside a zookeepr terminal, nothing a hook runs may reach the hosting instance.
# Its bin dir leaves PATH, then every ZOOKEEPR_* variable goes.
if [[ -n ${ZOOKEEPR_BIN_DIR:-} ]]; then
    IFS=: read -ra entries <<<"$PATH"
    PATH=""
    for entry in "${entries[@]}"; do
        [[ $entry == "$ZOOKEEPR_BIN_DIR" ]] || PATH+=${PATH:+:}$entry
    done
    export PATH
fi
while IFS= read -r var; do unset "$var"; done < <(compgen -e | grep '^ZOOKEEPR_' || true)

# Git exports GIT_DIR, GIT_INDEX_FILE and the like to its hooks; a check that creates repositories of its own (the
# selftests) must not inherit them. Call this once the hook has read what it needs from git.
drop_git_env() {
    local var
    for var in $(git rev-parse --local-env-vars); do unset "$var"; done
}

fail() {
    echo "zk-hooks: $hook: $*" >&2
    echo "zk-hooks: fix it, or skip this once with SKIP_ZK_HOOKS=1 (docs/RULES.md)" >&2
    exit 1
}

run() {
    echo "zk-hooks: $hook: $*" >&2
    "$@" || fail "\`$*\` failed"
}

python=python3
command -v python3 >/dev/null || python=python
