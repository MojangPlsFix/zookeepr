set -eu
# D54 deploy over the wsl.exe pipe (PLAN §WSL deploy, connect, keepalive). Run as
#   wsl.exe -d <distro> --exec /bin/sh -c '<this script>' sh <check|deploy> <root> <ver-hash8> <bytes> <sha256>
# <root> is relative to $HOME unless absolute (`.local/share/zookeepr`, or `.zookeepr-home/<hash8>` for an isolated
# ZOOKEEPR_HOME). `check` never reads stdin: it prints `ok` (binary verified, link reconciled), `missing` or
# `corrupt`. `deploy` reads exactly <bytes> bytes from stdin, verifies length and SHA-256, publishes, reconciles the
# link and prints `deployed`; on any failure it deletes its temp file and publishes nothing.
mode=$1 root=$2 key=$3 n=$4 s=$5
case $root in /*) ;; *) root=$HOME/$root ;; esac
d=$root/core/$key
b=$d/zookeepr
link() {
    mkdir -p "$root/bin"
    ln -sfn "$b" "$root/bin/zookeepr.tmp"
    mv -Tf "$root/bin/zookeepr.tmp" "$root/bin/zookeepr"
}
verified() {
    test -f "$1" && test -x "$1" && test "$(wc -c <"$1")" -eq "$n" &&
        test "$(sha256sum "$1" | cut -d' ' -f1)" = "$s"
}
case $mode in
check)
    if verified "$b"; then link; echo ok
    elif test -e "$b"; then echo corrupt
    else echo missing; fi
    ;;
deploy)
    mkdir -p "$d" "$root/bin"
    # Temp files of a deploy killed with SIGKILL (no trap runs) are swept here; the app's single-instance lock
    # means no other deploy of this root runs.
    rm -f "$d"/.z.*
    t=$(mktemp "$d/.z.XXXXXX")
    trap 'rm -f "$t"' EXIT
    trap 'exit 1' HUP INT TERM PIPE
    head -c "$n" >"$t"
    chmod 755 "$t"
    verified "$t" || { echo "short or corrupt: $(wc -c <"$t") of $n bytes" >&2; exit 1; }
    mv -f "$t" "$b"
    trap - EXIT
    link
    echo deployed
    ;;
*) echo "unknown mode $mode" >&2; exit 2 ;;
esac
