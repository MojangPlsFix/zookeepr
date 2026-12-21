#!/usr/bin/env bash
# ci/site-assets.sh's demo repos come up on `main` in the throwaway home, and a developer's global git config, named
# by an inherited GIT_CONFIG_GLOBAL, is neither read nor written.
#   bash ci/tests/site_assets_repos.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
fail=0
bad() { echo "site_assets_repos: FAIL: $*" >&2; fail=1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/home"
dev=$work/developer.gitconfig
printf '[init]\n\tdefaultBranch = trunk\n[user]\n\tname = Developer\n' >"$dev"
cp "$dev" "$work/before"
env -u GIT_CONFIG_SYSTEM HOME="$work/home" GIT_CONFIG_GLOBAL="$dev" GIT_CONFIG_NOSYSTEM=1 ci/site-assets.sh repos ||
    bad "site-assets.sh repos failed"
cmp -s "$dev" "$work/before" || bad "the developer's global git config changed: $(cat "$dev")"
for r in zookeepr ledgerline; do
    branch=$(env -u GIT_CONFIG_GLOBAL HOME="$work/home" git -C "$work/home/src/$r" symbolic-ref --short HEAD 2>&1) || true
    [[ $branch == main ]] || bad "$r is on '$branch', not main"
    author=$(env -u GIT_CONFIG_GLOBAL HOME="$work/home" git -C "$work/home/src/$r" log -1 --format=%an 2>&1) || true
    [[ $author == "Ada Brandt" ]] || bad "$r's commits are by '$author'"
done

((fail == 0)) && echo "site_assets_repos: ok"
exit "$fail"
