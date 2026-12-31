# zookeepr removes itself from this server. The app on the other end of the SSH connection sends this text when you tick
# "Also remove zookeepr", and /bin/sh runs it as you. It stops zookeepr's core, which ends the terminals that run in it,
# takes its session hooks and skills out of your agents' settings, and deletes zookeepr's own folders and its link
# ~/.local/bin/zookeepr. Nothing else goes.
#
# All of this is functions, which do nothing by themselves. The app adds the call as the last line, so a text that did
# not arrive whole does nothing:
#   zookeepr_leaves <id: random, marks the answer> <zookeepr's folder below your home> <1 for a test installation,
#   which keeps everything in that folder>

# One line for the app: removed, own (installed by hand, so it stays) or kept with the reason.
say() { printf '\n%s %s\n' "$id" "$*"; }

# Whether nobody holds the lock $1 any more. BusyBox has no `-w`; `core stop` has waited already.
ended() { flock -w 10 "$1" true 2>/dev/null || flock -n "$1" true; }

zookeepr_leaves() {
    set -eu
    id=${1:?} root=${2:?} isolated=${3:?}

    case "$isolated $root" in
        '0 .local/share/zookeepr' | '1 .zookeepr-home/'[!./]*) ;;
        *)
            say kept "$root is no folder of zookeepr's"
            return
            ;;
    esac
    # `sh` as root, or a login script, may have set another HOME.
    case ${HOME:-} in
        /*) ;;
        *)
            say kept 'HOME is not set there'
            return
            ;;
    esac
    case $(cd -P -- "$HOME" 2>/dev/null && pwd) in
        / | // | '')
            say kept "HOME is $HOME there, which is no home folder"
            return
            ;;
    esac

    # Settings of another zookeepr, which SSH can pass on, would lead to that one.
    # shellcheck disable=SC2046 # one name per word
    unset ZOOKEEPR_HOME $(env | sed -n 's/^\(ZOOKEEPR_[A-Z0-9_]*\)=.*/\1/p')

    root=$HOME/$root
    state=${XDG_STATE_HOME:-} run=${XDG_RUNTIME_DIR:-}
    case $state in /*) ;; *) state=$HOME/.local/state ;; esac
    # A core there keeps its copy of itself where XDG_DATA_HOME says; the app installs below the home.
    data=${XDG_DATA_HOME:-}
    case $data in /*) ;; *) data=$HOME/.local/share ;; esac
    state=$state/zookeepr run=$run/zookeepr data=$data/zookeepr
    if test "$isolated" = 1; then
        export ZOOKEEPR_HOME="$root"
        state=$root/state run=$root/run data=$root
    fi

    # The installer leaves this list, and what the app puts here is only a link into $root/core. Anything else is yours:
    # then zookeepr is a program of this computer too, with a window of its own perhaps.
    program=$root/bin/zookeepr
    own=no
    if test -e "$root/.install-manifest" || test -e "$data/.install-manifest"; then own=yes; fi
    if test -L "$program"; then
        case $(readlink "$program") in "$root/core"/*) ;; *) own=yes ;; esac
    elif test -e "$program"; then
        own=yes
    fi
    if test "$own" = yes; then
        say own
        return
    fi

    newest='' key=''
    if test -r "$root/core/newest"; then read -r newest key <"$root/core/newest" || :; fi
    if test -n "$newest" && test -x "$root/core/$key/zookeepr"; then program=$root/core/$key/zookeepr; fi
    if test -x "$program"; then
        said=$("$program" core stop --removed 2>&1 </dev/null) || case $said in
            *'no core is running'*) ;;
            *)
                say kept "$(printf '%s' "$said" | tail -n 1)"
                return
                ;;
        esac
        # The core holds this lock until it has ended.
        if test -f "$state/core.lock" && command -v flock >/dev/null && ! ended "$state/core.lock"; then
            say kept 'its core is still running'
            return
        fi
        if ! "$program" agent hooks remove >/dev/null 2>&1 </dev/null; then
            say kept 'its setup could not be taken out of your agents'
            return
        fi
    fi

    if test "$data" != "$root"; then
        for path in "$data"/core/* "$data"/core/.[!.]*; do
            if ours "core/${path##*/}" && test -e "$path" && ! drop "$path"; then
                say kept "$path could not be deleted"
                return
            fi
        done
        rmdir -- "$data/core" "$data" 2>/dev/null || :
    fi

    # The name for every terminal here, while it is the link that the app made.
    command=$HOME/.local/bin/zookeepr
    if test "$(readlink "$command")" = "$root/bin/zookeepr" && ! rm -f -- "${command:?}"; then
        say kept "$command could not be deleted"
        return
    fi

    # The programs last: a removal that breaks off before can be repeated.
    for folder in "$state" "$run" "$root"; do
        case $folder in /zookeepr) continue ;; esac
        if ! clear_out "$folder" || test -L "$folder" || { usual "$folder" && test -e "$folder"; }; then
            say kept "$folder could not be deleted"
            return
        fi
    done
    say removed
}

# ---- What zookeepr deletes (the same text in ssh-remove.sh, install.sh and install.ps1) ----

# Whether $1 is a name that zookeepr gives something in one of its folders.
ours() {
    case $1 in
        core.json* | workspace.json* | usage.json* | agent-versions.json* | setup.json* | errors.json* | app-errors.json* | tabs.json* | notes.json* | clones.json* | marks.json*) ;;
        ui.json* | config.toml* | core.log* | app.log* | holder.log* | core.lock | spawn.lock | errors.lock | app.lock) ;;
        harness-hooks-noticed | copilot-usage | terminal-bin | terminal-bin.new-* | zookeepr-toast.png) ;;
        update/zookeepr-* | update/.zookeepr-update | update/SHA256SUMS | update/unpack.* | update/install.*) ;;
        update/ready | update/error.txt) ;;
        files/t_* | files/.staging* | hooks/*.json* | hooks/lock | resume/programs | resume/*.json* | envs/*.json*) ;;
        core.sock | h-?????? | h-??????.json* | ask-????? | sl-t_*) ;;
        run/core.sock | run/h-?????? | run/h-??????.json* | run/ask-????? | run/sl-t_*) ;;
        core/newest | core/.newest-* | core/.tmp-* | core/.gc-* | core/[0-9]*.[0-9]*.[0-9]*-????????) ;;
        bin/zookeepr | bin/.zookeepr-* | bin/zookeepr.tmp.*) ;;
        *) return 1 ;;
    esac
}

# Whether the folder $1 stands where zookeepr makes its folders. Nothing else is in those.
usual() {
    case $1 in
        "$HOME/.local/share/zookeepr" | "$HOME/.local/state/zookeepr" | "$HOME/.config/zookeepr") ;;
        "/run/user/$(id -u)/zookeepr" | "$HOME/.zookeepr-home"/[!./]*) ;;
        *) return 1 ;;
    esac
}

# Takes zookeepr's folder $1 away, or fails. Where a link or an XDG variable of yours leads, files of yours may be in it
# too: there only what has a name of zookeepr's goes, and the folder itself when nothing else was in it.
clear_out() {
    for sub in '' core/ bin/ files/ hooks/ resume/ envs/ run/ update/; do
        for path in "$1/$sub"* "$1/$sub".[!.]*; do
            if ours "$sub${path##*/}" && { test -e "$path" || test -L "$path"; }; then drop "$path" || return; fi
        done
        if test -n "$sub" && test ! -L "$1/${sub%/}"; then rmdir -- "$1/${sub%/}" 2>/dev/null || :; fi
    done
    if test -L "$1"; then
        rmdir -- "$(readlink -f -- "$1")" 2>/dev/null || :
        drop "$1"
    elif usual "$1" && test -e "$1"; then
        drop "$1"
    else
        rmdir -- "$1" 2>/dev/null || :
    fi
}

# The only `rm` for more than one file, and the last thing here, so that no part of this text without the checks
# before it can delete. It refuses whatever is not zookeepr's, whoever asks.
drop() {
    case ${HOME:?} in /*) ;; *) return 1 ;; esac
    case $(cd -P -- "$HOME" && pwd) in / | // | '') return 1 ;; esac
    if ours 'a file of yours' || usual "$HOME"; then return 1; fi
    case ${1:?} in
        */../* | */..) return 1 ;;
        /*/zookeepr) usual "$1" || test -L "$1" || return 1 ;;
        /*/zookeepr/*) usual "$1" || ours "${1##*/zookeepr/}" || return 1 ;;
        *) usual "$1" || return 1 ;;
    esac
    rm -rf -- "${1:?}"
}
