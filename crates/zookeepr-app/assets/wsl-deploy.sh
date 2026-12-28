set -eu
# D54 deploy over the wsl.exe pipe (M1.W2, PLAN §WSL deploy, connect, keepalive). The app runs it as
#   wsl.exe -d <distro> --exec /bin/sh -c '<this script>' sh <check|deploy> <root> <ver>-<hash8> <bytes> <sha256>
# <root> is relative to $HOME unless absolute (`.local/share/zookeepr`, or `.zookeepr-home/<hash8>` for an isolated
# ZOOKEEPR_HOME). The last stdout line is `<status> <absolute root>`:
# - `check` never reads stdin: `ok` (binary verified, `bin/zookeepr` link reconciled), `missing` or `corrupt`;
# - `deploy` reads exactly <bytes> bytes from stdin into a temp file, verifies length and SHA-256, publishes it
#   (chmod 755, rename), reconciles the link and prints `deployed`. On any failure it deletes its temp file,
#   publishes nothing and exits non-zero with the reason on stderr.
# Both also link ~/.local/bin/zookeepr to `bin/zookeepr`, for every terminal of the distro (`command_link`).
mode=${1:?} root=${2:?} key=${3:?} n=${4:?} s=${5:?}
given=$root
case $root in /*) ;; *) root=$HOME/$root ;; esac
d=$root/core/$key
b=$d/zookeepr
# Always reconciled, also when the binary already existed, but never in the place of a zookeepr that somebody installed in
# the distro. A per-process temp name keeps concurrent deploys apart.
link() {
    if test -e "$root/.install-manifest"; then return; fi
    if test -e "$root/bin/zookeepr" && test ! -L "$root/bin/zookeepr"; then return; fi
    mkdir -p "$root/bin"
    l=$root/bin/zookeepr.tmp.$$
    ln -sfn "$b" "$l"
    mv -Tf "$l" "$root/bin/zookeepr" || { rm -f -- "${l:?}"; exit 1; }
    command_link
}
# `zookeepr` in ~/.local/bin, where that folder is, or where a login shell looks for programs in it (Fedora's does before it
# is there). Only where nothing has the name: a link of ours is right already, and anything else is somebody's. None for an
# isolated instance. The distro is connected without it too, so it is no failure when it cannot be made.
command_link() {
    if test "$given" != .local/share/zookeepr; then return 0; fi
    c=$HOME/.local/bin/zookeepr
    if test -e "$c" || test -L "$c"; then return 0; fi
    if test ! -d "$HOME/.local/bin"; then
        # Starting a shell takes its time: once for each version.
        if test "$mode" != deploy || ! on_login_path; then return 0; fi
        mkdir -p "$HOME/.local/bin" 2>/dev/null || return 0
    fi
    ln -s "$root/bin/zookeepr" "$c" 2>/dev/null || return 0
}
on_login_path() {
    p=$(timeout 5 "${SHELL:-/bin/sh}" -lc 'printenv PATH' 2>/dev/null </dev/null | tail -n 1)
    case ":$p:" in *":$HOME/.local/bin:"*) ;; *) return 1 ;; esac
}
verified() {
    test -f "$1" && test -x "$1" && test "$(wc -c <"$1")" -eq "$n" &&
        test "$(sha256sum "$1" | cut -d' ' -f1)" = "$s"
}
case $mode in
check)
    if verified "$b"; then
        link
        echo "ok $root"
    elif test -e "$b" || test -L "$b"; then
        echo "corrupt $root"
    else
        echo "missing $root"
    fi
    ;;
deploy)
    mkdir -p "$d" "$root/bin"
    # Temps of a deploy killed with SIGKILL (no trap runs); the age limit spares a concurrent deploy's temp.
    find "$d" -maxdepth 1 -name '.z.*' -mmin +10 -exec rm -f {} +
    t=$(mktemp "$d/.z.XXXXXX")
    trap 'rm -f -- "${t:?}"' EXIT
    trap 'exit 1' HUP INT TERM PIPE
    head -c "$n" >"$t"
    chmod 755 "$t"
    verified "$t" || { echo "short or corrupt: $(wc -c <"$t") of $n bytes" >&2; exit 1; }
    mv -f "$t" "$b"
    trap - EXIT
    link
    echo "deployed $root"
    ;;
*) echo "unknown mode $mode" >&2; exit 2 ;;
esac
