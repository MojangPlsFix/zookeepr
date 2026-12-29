# zookeepr connects to this server. The app on the other end of the SSH connection sends this text each time, and
# /bin/sh runs it as you. It needs no root and opens no port, and writes only in the folder $root, which is
# ~/.local/share/zookeepr, and one link beside it: ~/.local/bin/zookeepr, where nothing has that name.
#
#   0. Where zookeepr never was, it says so and waits: it writes nothing before the app says that you agreed.
#   1. It looks for zookeepr's own program in $root/core. If that is missing or damaged, the app sends it (11 MB).
#   2. It turns into that program, `zookeepr core connect`, which passes messages between the app and the zookeepr that
#      runs here. It ends with the SSH connection; your terminals go on.
#
# The app sets in front of this text: id (random, marks the answers of this run), root, key (version and hash of the
# program, the name of its folder), rank (the version as one number), bytes, sha256 and crc (of the program),
# isolated (1 for a test installation, which keeps everything in $root) and flags (for a test installation).
# What follows are functions; the last line calls them, so a text that did not arrive whole does nothing.

# One line for the app. It skips everything before the first line that starts with $id, so a login shell may print.
say() { printf '\n%s %s\n' "$id" "$*"; }

# Whether the file $1 is byte for byte the program the app has. cksum is for a server without sha256sum.
same() {
    test -f "$1" || return 1
    if command -v sha256sum >/dev/null; then
        test "$(sha256sum <"$1" | cut -d ' ' -f 1)" = "$sha256"
    else
        test "$(cksum <"$1")" = "$crc $bytes"
    fi
}

# Deletes the folder of this run, and never another.
drop_new() {
    case ${new:?} in */.local/share/zookeepr/core/.tmp-?* | */.zookeepr-home/?*/core/.tmp-?*) rm -rf -- "$new" ;; esac
}

# Whether $root/bin/zookeepr may be a link to the program here: not where you installed zookeepr yourself.
may_link() {
    if test -e "$root/.install-manifest"; then return 1; fi
    if test -L "$root/bin/zookeepr"; then
        case $(readlink "$root/bin/zookeepr") in "$core"/*) return 0 ;; *) return 1 ;; esac
    fi
    test ! -e "$root/bin/zookeepr"
}

# Links the program for typing `zookeepr` in any terminal here. Whatever has the name stays, and no file of your shell is
# changed. The connection works without it.
link_command() {
    if test "$isolated" = 1; then return 0; fi
    command=$HOME/.local/bin/zookeepr
    if test -e "$command" || test -L "$command"; then return 0; fi
    mkdir -p "$HOME/.local/bin" 2>/dev/null && ln -s "$root/bin/zookeepr" "$command" 2>/dev/null || return 0
}

connects() {
    set -eu
    system="$(uname -s) $(uname -m)"
    if test "$system" != 'Linux x86_64'; then
        say unsupported "$system"
        exit 0
    fi

    # Settings of another zookeepr, which SSH can pass on, would lead to that one.
    # shellcheck disable=SC2046 # one name per word
    unset ZOOKEEPR_HOME $(env | sed -n 's/^\(ZOOKEEPR_[A-Z0-9_]*\)=.*/\1/p')

    case ${HOME:-} in
        /*) ;;
        *)
            echo 'HOME is not set there' >&2
            exit 1
            ;;
    esac
    root=$HOME/${root:?}
    core=$root/core

    # zookeepr is not set up here, or was removed. Nothing is written before you said yes.
    if test ! -e "$core"; then
        say new
        read -r agreed || exit 0
        if test "$agreed" != yes; then exit 0; fi
    fi

    # Computers with different versions may share this server. The newest version that was ever here is the one that runs:
    # an older one could not read what it saved.
    newest=0 newest_key=
    if test -r "$core/newest"; then read -r newest newest_key <"$core/newest" || :; fi
    if test "$newest" -gt "$rank" && test -x "$core/$newest_key/zookeepr"; then
        rank=$newest key=$newest_key
        answer=ready
    elif test -x "$core/$key/zookeepr" && same "$core/$key/zookeepr"; then
        answer=ready
    else
        # The program arrives in a folder of its own and gets its place only when it is whole and runs. If the connection
        # breaks before, the folder is deleted again.
        new=$core/.tmp-${id:?}
        mkdir -p "$core"
        trap drop_new EXIT
        trap 'exit 1' HUP INT TERM PIPE
        mkdir -m 700 "$new"
        say missing
        head -c "$bytes" >"$new/zookeepr"
        if ! same "$new/zookeepr"; then
            say damaged "$(wc -c <"$new/zookeepr")"
            exit 1
        fi
        chmod 755 "$new/zookeepr"
        if ! "$new/zookeepr" --version </dev/null >/dev/null; then
            say cannot-run "$root"
            exit 1
        fi
        mkdir -p "$core/$key"
        # Another computer may have put the same program there meanwhile. Then that one stays: it may be running.
        ln "$new/zookeepr" "$core/$key/zookeepr" 2>/dev/null ||
            { test -x "$core/$key/zookeepr" && same "$core/$key/zookeepr"; } ||
            mv -f "$new/zookeepr" "$core/$key/zookeepr"
        drop_new
        answer=installed
    fi

    # Remembers the newest version, and links it as $root/bin/zookeepr for typing it by hand. A full disk does not matter.
    if test "$newest $newest_key" != "$rank $key"; then
        { echo "$rank $key" >"$core/.newest-$id" && mv -f "$core/.newest-$id" "$core/newest"; } || rm -f "$core/.newest-$id"
        if may_link; then
            {
                mkdir -p "$root/bin" && ln -s "$core/$key/zookeepr" "$root/bin/.zookeepr-$id" &&
                    mv -f "$root/bin/.zookeepr-$id" "$root/bin/zookeepr" && link_command
            } || rm -f "$root/bin/.zookeepr-$id"
        fi
    fi

    if test "$isolated" = 1; then export ZOOKEEPR_HOME="$root"; fi
    say "$answer" "$key" "$root"
    # shellcheck disable=SC2086 # flags are words
    exec env $flags "$core/$key/zookeepr" core connect
}

connects
