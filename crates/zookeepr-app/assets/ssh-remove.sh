# zookeepr removes itself from this server. The app on the other end of the SSH connection sends this text when you tick
# "Also remove zookeepr", and /bin/sh runs it as you. It stops zookeepr's core, which ends the terminals that run in it,
# takes its session hooks and skills out of your agents' settings, and deletes zookeepr's own folders. Nothing else goes.
#
# The app sets in front of this text: id (random, marks the answer), root (zookeepr's folder below your home) and
# isolated (1 for a test installation, which keeps everything in $root).
set -eu

# One line for the app: removed, own (installed by hand, so it stays) or kept with the reason.
say() { printf '\n%s %s\n' "$id" "$*"; }

# Settings of another zookeepr, which SSH can pass on, would lead to that one.
# shellcheck disable=SC2046 # one name per word
unset ZOOKEEPR_HOME $(env | sed -n 's/^\(ZOOKEEPR_[A-Z0-9_]*\)=.*/\1/p')

root=$HOME/$root
state=${XDG_STATE_HOME:-$HOME/.local/state}/zookeepr
if test "$isolated" = 1; then
    export ZOOKEEPR_HOME="$root"
    state=$root/state
fi

# The installer leaves this list, and what the app puts here is only a link into $root/core. Anything else is yours:
# then zookeepr is a program of this computer too, with a window of its own perhaps.
program=$root/bin/zookeepr
own=no
if test -e "$root/.install-manifest"; then own=yes; fi
if test -L "$program"; then
    case $(readlink "$program") in "$root/core"/*) ;; *) own=yes ;; esac
elif test -e "$program"; then
    own=yes
fi
if test "$own" = yes; then
    say own
    exit 0
fi

newest='' key=''
if test -r "$root/core/newest"; then read -r newest key <"$root/core/newest" || :; fi
if test -n "$newest" && test -x "$root/core/$key/zookeepr"; then program=$root/core/$key/zookeepr; fi
if test -x "$program"; then
    said=$("$program" core stop 2>&1 </dev/null) || case $said in
        *'no core is running'*) ;;
        *)
            say kept "$(printf '%s' "$said" | tail -n 1)"
            exit 0
            ;;
    esac
    # The core holds this lock until it has ended.
    if test -f "$state/core.lock" && command -v flock >/dev/null && ! flock -w 10 "$state/core.lock" true; then
        say kept 'its core is still running'
        exit 0
    fi
    if ! "$program" agent hooks remove >/dev/null 2>&1 </dev/null; then
        say kept 'its setup could not be taken out of your agents'
        exit 0
    fi
fi

rm -rf "$root"
if test "$isolated" != 1; then
    rm -rf "$state"
    if test -n "${XDG_RUNTIME_DIR:-}"; then rm -rf "$XDG_RUNTIME_DIR/zookeepr"; fi
fi
say removed
