#!/usr/bin/env bash
# AC-BUILD-27 (docs/RULES.md): the git hooks block what they promise. In a scratch repository with this checkout's
# .githooks/ and checkers: a misformatted Rust file, a Rust file over 32 KB, a duplicate AC id and a byte-exact (`-text`)
# file stripped of its CRs each stop `git commit`, also in a linked worktree; two branches that each add the same AC
# id stop `git merge`; SKIP_ZK_HOOKS=1 lets a commit through; the pre-push hook runs `just precheck` (a stand-in
# recipe here), its failure stops `git push`, and it sees none of the hosting zookeepr terminal's ZOOKEEPR_* variables
# nor its bin dir on PATH.
#   bash ci/tests/hooks.sh
set -euo pipefail
src=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
bad() { echo "hooks: FAIL: $*" >&2; fail=1; }

# No developer or system git config leaks in (signing, a global hooksPath, the default branch).
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=hooks GIT_AUTHOR_EMAIL=hooks@example.invalid
export GIT_COMMITTER_NAME=hooks GIT_COMMITTER_EMAIL=hooks@example.invalid

repo=$work/repo
mkdir -p "$repo/ci" "$repo/docs/acceptance" "$repo/docs/ui" "$repo/crates/fx/src"
cp -R "$src/.githooks" "$repo/"
cp "$src/ci/file-size-check.py" "$src/ci/ac-ids-check.py" "$src/ci/merge-markers.sh" "$repo/ci/"
cp "$src/rust-toolchain.toml" "$src/rustfmt.toml" "$repo/"
: >"$repo/ci/file-size-allow.txt"
printf '[workspace]\nmembers = ["crates/fx"]\nresolver = "3"\n' >"$repo/Cargo.toml"
printf '[package]\nname = "fx"\nversion = "0.1.0"\nedition = "2024"\npublish = false\n' >"$repo/crates/fx/Cargo.toml"
printf 'pub fn ok() -> u8 {\n    1\n}\n' >"$repo/crates/fx/src/lib.rs"
printf '| AC-FX-01 | first |\n' >"$repo/docs/acceptance/fx.md"
printf '| AC-UI-01 | first |\n' >"$repo/docs/ui/ACCEPTANCE.md"
printf 'THIRD-PARTY-NOTICES -text\n' >"$repo/.gitattributes"
printf 'MIT\nApache\r\n  licence text\r\n' >"$repo/THIRD-PARTY-NOTICES"
cat >"$repo/justfile" <<'EOF'
set shell := ["bash", "-euo", "pipefail", "-c"]
precheck:
    env > "${HOOKS_ENV_OUT:?}"
    test ! -e precheck-fails
EOF
git -C "$repo" init -q -b main
git -C "$repo" config core.hooksPath .githooks
git -C "$repo" add -A
# The base carries a justfile (which would run ci-lint, absent here); every later commit goes through the hooks.
SKIP_ZK_HOOKS=1 git -C "$repo" commit -q -m base
printf 'pub fn ok() -> u8 {\n    2\n}\n' >"$repo/crates/fx/src/lib.rs"
printf '| AC-FX-02 | second |\n' >>"$repo/docs/acceptance/fx.md"
git -C "$repo" commit -q -am "clean change" 2>"$work/err" || bad "a clean commit was refused: $(cat "$work/err")"

# commit_refused <dir> <what> <expected stderr pattern>: stage everything, expect the commit to fail, then drop it.
commit_refused() {
    local dir=$1 what=$2 pattern=$3
    git -C "$dir" add -A
    if git -C "$dir" commit -q -m "$what" 2>"$work/err"; then
        bad "$what was committed"
        git -C "$dir" reset -q --hard HEAD~1
    elif ! grep -q -- "$pattern" "$work/err"; then
        bad "$what: refused without naming it (want /$pattern/): $(cat "$work/err")"
    fi
    git -C "$dir" reset -q --hard HEAD
    git -C "$dir" clean -q -fd
}

printf 'pub fn ok( )->u8{1}\n' >"$repo/crates/fx/src/lib.rs"
commit_refused "$repo" "a misformatted file" "just fmt"

printf 'pub fn ok( )->u8{1}\n' >"$repo/crates/fx/src/lib.rs"
git -C "$repo" add -A
SKIP_ZK_HOOKS=1 git -C "$repo" commit -q -m skipped 2>"$work/err" || bad "SKIP_ZK_HOOKS=1 did not skip: $(cat "$work/err")"
git -C "$repo" reset -q --hard HEAD~1

awk 'BEGIN { for (i = 0; i < 1200; i++) print "// filler line to pass the limit" }' >"$repo/crates/fx/src/big.rs"
commit_refused "$repo" "a file over 32 KB" "bytes > 32768"

printf '| AC-FX-01 | claimed again |\n' >>"$repo/docs/ui/ACCEPTANCE.md"
commit_refused "$repo" "a duplicate AC id" "AC-FX-01 is defined 2 times"

tr -d '\r' <"$repo/THIRD-PARTY-NOTICES" >"$work/lf" && cp "$work/lf" "$repo/THIRD-PARTY-NOTICES"
commit_refused "$repo" "a byte-exact file rewritten with LF endings" "lost all 2 CRs"

# The attributes in the index, not an unstaged edit, determine whether the staged blob is byte-exact.
cp "$work/lf" "$repo/THIRD-PARTY-NOTICES"
git -C "$repo" add THIRD-PARTY-NOTICES
: >"$repo/.gitattributes"
if git -C "$repo" commit -q -m "unstaged attributes" 2>"$work/err"; then
    bad "unstaged attributes allowed a CR-stripped staged file"
    git -C "$repo" reset -q --hard HEAD~1
elif ! grep -q "lost all 2 CRs" "$work/err"; then
    bad "unstaged attributes: refusal did not identify lost CRs: $(cat "$work/err")"
fi
git -C "$repo" reset -q --hard HEAD

printf 'more\n' >>"$repo/THIRD-PARTY-NOTICES"
git -C "$repo" commit -q -am "notices grow" 2>"$work/err" || bad "an edit keeping the CRs was refused: $(cat "$work/err")"

wt=$work/wt
git -C "$repo" worktree add -q -b side "$wt"
printf 'pub fn ok( )->u8{1}\n' >"$wt/crates/fx/src/lib.rs"
commit_refused "$wt" "a misformatted file in a worktree" "just fmt"

printf '| D7 | one side |\n| D7a | another decision |\n| D7 | the other side |\n' >"$repo/docs/DECISIONS.md"
commit_refused "$repo" "a decision twice" "decisions twice.*: D7$"

# Two branches each claim the next id in a different file: no conflict, so only the merge hook can see it.
git -C "$repo" switch -q -c left
printf '| AC-FX-03 | left |\n' >>"$repo/docs/acceptance/fx.md"
git -C "$repo" commit -q -am left
git -C "$repo" switch -q -c right main
printf '| AC-FX-03 | right |\n' >>"$repo/docs/ui/ACCEPTANCE.md"
git -C "$repo" commit -q -am right
if git -C "$repo" merge -q --no-edit left 2>"$work/err"; then
    bad "a merge that defines AC-FX-03 twice went through"
elif ! grep -q "AC-FX-03 is defined 2 times" "$work/err"; then
    bad "the merge was refused without naming the duplicate: $(cat "$work/err")"
fi
git -C "$repo" merge --abort 2>/dev/null || true
git -C "$repo" switch -q main

git init -q --bare "$work/remote.git"
git -C "$repo" remote add origin "$work/remote.git"
zkbin=$work/zk-bin
mkdir -p "$zkbin"
touch "$repo/precheck-fails"
if env ZOOKEEPR_SOCKET=/zk/run/core.sock ZOOKEEPR_TERMINAL_ID=t_00000001 ZOOKEEPR_ENV=native ZOOKEEPR_HOME=/zk/home \
    ZOOKEEPR_BIN_DIR="$zkbin" PATH="$zkbin:$PATH:$zkbin" HOOKS_ENV_OUT="$work/env" \
    git -C "$repo" push -q origin main 2>"$work/err"; then
    bad "a push went through although \`just precheck\` failed"
fi
[[ -s $work/env ]] || bad "the pre-push hook did not run \`just precheck\`: $(cat "$work/err")"
! grep -q '^ZOOKEEPR_' "$work/env" || bad "ZOOKEEPR_* reached precheck: $(grep '^ZOOKEEPR_' "$work/env" | tr '\n' ' ')"
! sed -n 's/^PATH=//p' "$work/env" | tr ':' '\n' | grep -Fxq "$zkbin" || bad "the zookeepr bin dir stayed on PATH"
rm "$repo/precheck-fails"
HOOKS_ENV_OUT="$work/env" git -C "$repo" push -q origin main 2>"$work/err" || bad "a clean push was refused: $(cat "$work/err")"

if HOOKS_ENV_OUT="$work/env" git -C "$repo" push -q origin right 2>"$work/err"; then
    bad "a push from the wrong checkout succeeded"
fi
grep -q 'check out the commit for refs/heads/right' "$work/err" || bad "the wrong checkout was not diagnosed"

cp "$repo/crates/fx/src/lib.rs" "$work/lib.rs"
printf '\n// Not part of the pushed commit.\n' >>"$repo/crates/fx/src/lib.rs"
if HOOKS_ENV_OUT="$work/env" git -C "$repo" push -q origin main:dirty 2>"$work/err"; then
    bad "a push with tracked changes succeeded"
fi
grep -q 'commit tracked changes before pushing' "$work/err" || bad "the tracked changes were not diagnosed"
cp "$work/lib.rs" "$repo/crates/fx/src/lib.rs"

git -C "$repo" tag -a hook-check -m "annotated release tag"
HOOKS_ENV_OUT="$work/env" git -C "$repo" push -q origin hook-check 2>"$work/err" ||
    bad "an annotated tag for the checked-out commit was refused: $(cat "$work/err")"
touch "$repo/precheck-fails"
HOOKS_ENV_OUT="$work/env" git -C "$repo" push -q origin :refs/tags/hook-check 2>"$work/err" ||
    bad "a deletion-only push was refused: $(cat "$work/err")"
git -C "$repo" notes --ref e2e-wsl2 add -m "test evidence"
HOOKS_ENV_OUT="$work/env" git -C "$repo" push -q origin refs/notes/e2e-wsl2 2>"$work/err" ||
    bad "an evidence notes push was refused: $(cat "$work/err")"

if ((fail)); then
    exit 1
fi
echo "hooks: ok (fmt, file size, AC ids, byte-exact CRs, decisions, merge, worktree, skip, pre-push, env scrub)"
