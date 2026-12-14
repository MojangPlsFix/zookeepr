#!/usr/bin/env bash
# Builds the S5 spike and stages everything under C:\dev\zk-s5 (Windows side, driven from WSL like ci/win.sh):
#   linux\s5, linux\zookeepr (the musl build of this tree), win\s5-win.exe, win\s5-gui.exe, win\zookeepr.exe.
# The Windows zookeepr.exe comes from a private clone C:\dev\zk-s5\repo: a snapshot commit of this working tree
# (scratch index, as `ci/win.sh sync` does) pushed to the bare relay as refs/heads/s5-head, so the shared
# C:\dev\zookeepr clone is never touched.
set -euo pipefail
cd "$(dirname "$0")"
. "$HOME/.cargo/env"
CMD=/mnt/c/Windows/System32/cmd.exe
S5=/mnt/c/dev/zk-s5
win() { (cd /mnt/c && "$CMD" /d /c "set PATH=%USERPROFILE%\\.cargo\\bin;%PATH%&& $*" 2>&1) | tr -d '\r'; }
mkdir -p "$S5"/{linux,win,reports,homes}

cargo build --release --target x86_64-unknown-linux-musl --bin s5
cp target/x86_64-unknown-linux-musl/release/s5 "$S5/linux/s5"
(cd ../.. && just build-musl)
cp ../../target/x86_64-unknown-linux-musl/release/zookeepr "$S5/linux/zookeepr"

rsync -a --delete --exclude target ./ "$S5/spike/"
win "cd /d C:\\dev\\zk-s5\\spike && cargo build --release"
cp "$S5"/spike/target/release/{s5-win,s5-gui}.exe "$S5/win/"

idx=$(mktemp)
cp "$(git -C ../.. rev-parse --absolute-git-dir)/index" "$idx"
tree=$(cd ../.. && GIT_INDEX_FILE=$idx bash -c 'git add -A -- crates Cargo.toml Cargo.lock && git write-tree')
rm -f "$idx"
sha=$(git -C ../.. commit-tree "$tree" -p HEAD -m "wip: s5 snapshot of the working tree")
echo "snapshot $sha (tree $tree)"
git -C ../.. push --quiet --force /mnt/c/dev/zookeepr.git "$sha:refs/heads/s5-head"
if [[ ! -d $S5/repo/.git ]]; then
    win "git -c core.autocrlf=false clone --quiet -b s5-head C:\\dev\\zookeepr.git C:\\dev\\zk-s5\\repo"
    cp -r /mnt/c/dev/zookeepr/third_party "$S5/repo/"
fi
win "cd /d C:\\dev\\zk-s5\\repo && git fetch --quiet origin s5-head && git checkout --quiet --force --detach FETCH_HEAD && cargo build --locked -p zookeepr --target x86_64-pc-windows-msvc"
d=$S5/repo/target/x86_64-pc-windows-msvc/debug
cp -r "$d"/{zookeepr.exe,ghostty-vt.dll,conpty} "$S5/win/"
sha256sum "$S5/linux/zookeepr"
