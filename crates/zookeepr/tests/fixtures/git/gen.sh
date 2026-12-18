#!/bin/sh
# Regenerates the git porcelain fixtures from real git in temp repos (`just git-fixtures-record [dir]`). Run from
# anywhere; writes next to itself, or into the directory given as the one argument (created).
set -eu
out=${1:-$(dirname "$0")}; mkdir -p "$out"; out=$(cd "$out" && pwd)
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
export LC_ALL=C GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0 GIT_CONFIG_NOSYSTEM=1 HOME="$t/home"
mkdir -p "$HOME"
git config --global user.name fixture; git config --global user.email f@x
git config --global init.defaultBranch main; git config --global core.quotePath true
git --version > "$out/git-version.txt"
# `git worktree list -z` is git 2.36+: an older git records only the newline form (the one the version gate picks for it).
zform=$(git --version | awk '{ split($3, v, "."); print (v[1] > 2 || (v[1] == 2 && v[2] >= 36)) ? 1 : 0 }')
[ "$zform" = 1 ] || rm -f "$out/worktree-list-z.bin" "$out/worktree-list-bare-z.bin"
cd "$t"
# remote with main + a branch that later disappears (gone upstream)
git init -q up; (cd up; echo a > a; git add a; git commit -qm a; git branch gone-br; git branch side)
git clone -q up repo; cd repo
git branch -q --track gone-br origin/gone-br; git branch -q --track side origin/side
git -C ../up branch -qD gone-br; git fetch -q --prune
# ahead/behind on main
echo b > b; git add b; git commit -qm b
(cd ../up; echo c > c; git add c; git commit -qm c); git fetch -q
# linked worktrees: detached, locked, prunable, unicode/spaces/newline names
git worktree add -q --detach "../wt detached" HEAD
git worktree add -q -b locked-br ../wt-locked; git worktree lock --reason "on usb" ../wt-locked
git worktree add -q -b prune-br ../wt-prune; rm -rf ../wt-prune
git worktree add -q -b uni-br "../wt-ünï 空 白"
git worktree add -q -b nl-br "../wt
nl"
git worktree add -q -b q-br "../wt-q\"uote"; git worktree lock --reason "$(printf "multi\nline \"r\" \303\251")" "../wt-q\"uote"
# status: rename, modified, staged, untracked, unicode/spaces/newline names
echo r > "old name"; echo m > mod; git add .; git commit -qm files
git mv "old name" "new näme"; echo x >> mod; echo y > "un tracked
nl"; echo s > staged; git add staged
git worktree list --porcelain > "$out/worktree-list.txt"
if [ "$zform" = 1 ]; then git worktree list --porcelain -z > "$out/worktree-list-z.bin"; fi
git status --porcelain=v2 --branch -z > "$out/status-ahead-behind.bin"
git status --porcelain=v2 --branch -z --untracked-files=no > "$out/status-uno.bin"
(cd "../wt detached"; git status --porcelain=v2 --branch -z > "$out/status-detached.bin")
# unmerged: both-added and both-modified in the locked worktree
(cd ../wt-locked; echo base > bm; git add bm; git commit -qm base
 git checkout -q -b ca; echo 1 > cf; echo 1 > bm; git add .; git commit -qm 1
 git checkout -q locked-br; echo 2 > cf; echo 2 > bm; git add .; git commit -qm 2
 git merge -q ca >/dev/null 2>&1 || true; echo u > untracked
 git status --porcelain=v2 --branch -z > "$out/status-conflict.bin")
git stash -q -u; git checkout -q gone-br; git status --porcelain=v2 --branch -z > "$out/status-gone.bin"
git checkout -q -f main
fmt='%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)'
git for-each-ref --format="$fmt" refs/heads refs/remotes/origin > "$out/for-each-ref.bin"
# fresh repo: no commits yet
git init -q ../empty; (cd ../empty; git status --porcelain=v2 --branch -z > "$out/status-initial.bin")
# bare repo with a linked worktree
git clone -q --bare ../up ../bare.git
git -C ../bare.git worktree add -q ../wt-of-bare main
git -C ../bare.git worktree list --porcelain > "$out/worktree-list-bare.txt"
if [ "$zform" = 1 ]; then git -C ../bare.git worktree list --porcelain -z > "$out/worktree-list-bare-z.bin"; fi
# RS-sectioned batch exactly as the refresh script (docs/research/projects-worktrees.md §3)
root=$PWD
{ printf '\036L\0'; git -C "$root" worktree list --porcelain; printf '\036R\0'
  git -C "$root" for-each-ref --format="$fmt" refs/heads refs/remotes/origin
  for d in "$root" "$t/wt detached" "$t/wt-prune"; do
    printf '\036S%s\0' "$d"; git -C "$d" --no-optional-locks status --porcelain=v2 --branch -z --untracked-files=normal 2>/dev/null || true
  done; } > "$out/batch.bin"
# paths in fixtures are temp-dir specific; record the prefix so tests can strip it
printf '%s' "$t" > "$out/tmp-prefix.txt"
