#!/usr/bin/env bash
# S5 deploy rows (D54) against the throwaway distro, driven from Windows through s5-win.exe (the wsl.exe pipe).
# Each case runs as a brand-new user, so the home is fresh and empty (no ~/.local).
set -uo pipefail
D=${D:-zk-s5-test}
WSL=/mnt/c/Windows/System32/wsl.exe
S5WIN='C:\dev\zk-s5\win\s5-win.exe'
BIN='C:\dev\zk-s5\linux\zookeepr'
SHA=$(sha256sum /mnt/c/dev/zk-s5/linux/zookeepr | cut -d' ' -f1)
N=$(stat -c %s /mnt/c/dev/zk-s5/linux/zookeepr)
KEY=0.1.0-${SHA:0:8}
U=${U:-zkfresh$$}
w() { (cd /mnt/c && "$@" 2>&1) | tr -d '\r'; }
in_d() { w "$WSL" -d "$D" -u "$1" --exec sh -c "$2"; }
deploy() { w /mnt/c/dev/zk-s5/win/s5-win.exe deploy --distro "$D" --user "$U" --file "$BIN" --sha "$SHA" --key "$KEY" "$@"; }
state() {
    in_d "$U" 'r=$HOME/.local/share/zookeepr; echo "  tree:"; (cd "$HOME" && find .local -printf "    %y %m %s %p -> %l\n" 2>/dev/null | sort) || echo "    (no ~/.local)";
        test -x "$r/core/'"$KEY"'/zookeepr" && echo "  run: $("$r/bin/zookeepr" --version)"'
}

echo "== bundle: $N bytes, sha256 $SHA, key $KEY, user $U"
in_d root "useradd -m -s /bin/bash $U && ls -A /home/$U | tr '\n' ' '; echo"
echo "== 1. fresh, empty home: check + deploy"
state
deploy
state
echo "== 2. second start: check only, no redeploy"
deploy
echo "== 3. missing bin/zookeepr link while the binary exists"
in_d "$U" 'rm "$HOME/.local/share/zookeepr/bin/zookeepr"; ls -A "$HOME/.local/share/zookeepr/bin"'
deploy
state
echo "== 4. link pointing elsewhere is reconciled"
in_d "$U" 'ln -sfn /bin/true "$HOME/.local/share/zookeepr/bin/zookeepr"'
deploy
in_d "$U" 'readlink "$HOME/.local/share/zookeepr/bin/zookeepr"'
echo "== 5. corrupt existing binary (one flipped byte, same size, still executable)"
in_d "$U" 'b=$HOME/.local/share/zookeepr/core/'"$KEY"'/zookeepr; printf "\377" | dd of="$b" bs=1 seek=4096 conv=notrunc status=none; ls -l "$b"'
deploy
state
echo "== 6. truncated existing binary"
in_d "$U" 'truncate -s 1000000 "$HOME/.local/share/zookeepr/core/'"$KEY"'/zookeepr"'
deploy
state
echo "== 7. fresh user, deploy truncated mid-pipe (stdin closed after 2 MiB): nothing published, temp removed"
U=${U}b
in_d root "useradd -m -s /bin/bash $U"
deploy --truncate-at 2097152
state
echo "== 7b. the next run succeeds"
deploy
state
echo "== 8. fresh user, wsl.exe killed mid-pipe after 2 MiB"
U=${U}c
in_d root "useradd -m -s /bin/bash $U"
deploy --kill-at 2097152
sleep 2
state
echo "== 8b. the next run succeeds (and sweeps any stale temp)"
deploy
state
echo "== 9. isolated instance root (.zookeepr-home/<hash8>)"
deploy --root .zookeepr-home/0badc0de
in_d "$U" 'ls -l "$HOME/.zookeepr-home/0badc0de/bin"'
echo "== 10. cost of the check on a deployed binary (5 runs)"
for _ in 1 2 3 4 5; do deploy | grep check; done
