#!/usr/bin/env bash
# zookeepr installer for Linux (M5.B2, D55, AC-PKG-14/15). Per user: nothing is written outside the data directory
# (~/.local/share), except the opt-in links in ~/.local/bin; sudo is never used.
#
#   install.sh [--archive FILE] [--checksums FILE] [--version V [--base-url URL]] [--global]
#   install.sh --update DIR
#   install.sh --uninstall [--purge] [--force]
#   curl -fsSL https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.sh | bash
#
# Where the release comes from, first match wins:
#   --archive FILE   a zookeepr-<ver>-linux-x86_64.tar.gz, verified against SHA256SUMS (--checksums, default: the file
#                    beside it)
#   --version V      downloads that release's tarball and SHA256SUMS (--base-url overrides the GitHub release URL)
#   a tarball beside this script, verified against the SHA256SUMS beside it
#   the unpacked tarball this script sits in (bin/zookeepr-app beside it): when <folder name>.tar.gz and SHA256SUMS sit
#                    beside the folder, that tarball is verified and installed; otherwise there is nothing to verify, and
#                    it says so
#   otherwise        (`curl … | bash`) downloads the release named by $ZOOKEEPR_VERSION, else the latest one (its
#                    SHA256SUMS first, which names the tarball); $ZOOKEEPR_RELEASE_URL overrides where from
#
# --update DIR is what the app's "Update now" runs, while the app is still open: DIR holds the release's tarball and
# SHA256SUMS, and the release's programs must run here before anything is replaced. The app then restarts itself.
#
# Files go to ${XDG_DATA_HOME:-~/.local/share}/zookeepr/{bin,LICENSE,THIRD-PARTY-NOTICES,licenses} (its core/ directory,
# where the daemon keeps its versioned copies, is never touched), ~/.local/share/applications/zookeepr.desktop and the
# hicolor icons. --global also links ~/.local/bin/zookeepr and zookeepr-app. Every installed path is listed in
# <install dir>/.install-manifest, which --uninstall follows. --uninstall first stops this install's core and takes its
# agent setup (session hooks and skills) out of the harness configs; --purge (with --uninstall) also deletes the install dir completely, the
# state (~/.local/state/zookeepr) and the config (~/.config/zookeepr). A running zookeepr app would start the core
# again: --uninstall is refused until it has quit (tray icon, Quit), and with --force it quits the app itself. Run
# inside a terminal of this install, --uninstall would end that terminal with the core: it is refused there unless
# --force is given, and with --force the core stop and the removal finish detached from that terminal (a log in $TMPDIR
# says how).
set -euo pipefail
umask 022

RELEASES=https://github.com/MojangPlsFix/zookeepr/releases
MANIFEST_NAME=.install-manifest

die() { echo "install.sh: $*" >&2; exit 1; }
note() { echo "install.sh: $*"; }
usage() { sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]:-/dev/null}" | sed '$d; s/^# \{0,1\}//'; }

archive='' checksums='' version='' base_url='' global=0 uninstall=0 purge=0 force=0 update=''
while (($#)); do
    case $1 in
        --archive) (($# > 1)) || die "$1 needs a value"; archive=$2; shift 2 ;;
        --checksums) (($# > 1)) || die "$1 needs a value"; checksums=$2; shift 2 ;;
        --version) (($# > 1)) || die "$1 needs a value"; version=${2#v}; shift 2 ;;
        --base-url) (($# > 1)) || die "$1 needs a value"; base_url=$2; shift 2 ;;
        --global) global=1; shift ;;
        --update) (($# > 1)) || die "$1 needs a value"; update=$2; shift 2 ;;
        --uninstall) uninstall=1; shift ;;
        --purge) purge=1; shift ;;
        --force) force=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; die "unknown argument $1" ;;
    esac
done
((!purge || uninstall)) || die "--purge goes with --uninstall"
((!force || uninstall)) || die "--force goes with --uninstall"
[[ -z $update ]] || ((!uninstall)) || die "--update does not go with --uninstall"
[[ -n ${HOME:-} && $HOME == /* ]] || die "HOME is not an absolute path"

data=${XDG_DATA_HOME:-}
[[ $data == /* ]] || data=$HOME/.local/share
dest=$data/zookeepr
manifest=$dest/$MANIFEST_NAME
apps=$data/applications
icons=$data/icons/hicolor
bindir=$HOME/.local/bin
state=${XDG_STATE_HOME:-}; [[ $state == /* ]] || state=$HOME/.local/state
config=${XDG_CONFIG_HOME:-}; [[ $config == /* ]] || config=$HOME/.config
LINKS=(zookeepr zookeepr-app)

# ---- uninstall ---------------------------------------------------------------------------------------------------

# A link is ours only while it still points into the install dir.
remove_links() {
    local name link target
    for name in "${LINKS[@]}"; do
        link=$bindir/$name
        [[ -L $link ]] || continue
        target=$(readlink "$link")
        case $target in
            "$dest"/*) rm -f -- "$link"; note "removed $link" ;;
            *) note "left $link (it points to $target)" ;;
        esac
    done
}

# Stops this install's core and removes its agent setup (session hooks and skills); never those of the terminal this runs in (a dev instance's,
# for one).
stop_core() {
    [[ -x $dest/bin/zookeepr ]] || return 0
    local cli=(env -u ZOOKEEPR_SOCKET -u ZOOKEEPR_TERMINAL_ID -u ZOOKEEPR_ENV -u ZOOKEEPR_BIN_DIR -u ZOOKEEPR_HOME
        -u ZOOKEEPR_STATE_DIR "$dest/bin/zookeepr") said
    if ! said=$("${cli[@]}" core stop 2>&1) && [[ $said != *'no core is running'* ]]; then
        note "core stop failed, so a core or its terminals may still run: $said"
    fi
    # Without a core it stops the records itself, and says so on a line of its own when it cannot.
    local hint
    if hint=$(grep -F 'the next start may bring terminals back' <<<"$said"); then note "$hint"; fi
    # The core holds core.lock until it has exited, wherever its socket is.
    local lock=$state/zookeepr/core.lock
    if [[ -f $lock ]] && command -v flock >/dev/null && ! flock -n "$lock" true; then
        die "zookeepr's core still runs and could not be stopped (core stop: $said); nothing was uninstalled"
    fi
    "${cli[@]}" agent hooks remove || note "agent hooks remove failed: zookeepr's session hooks may be left behind"
}

# Stopping the core of this install hangs up the terminal this runs in: SIGHUP, then SIGKILL for its process groups,
# and with systemd the end of its PTY holder's unit, whose control group this process is in. So the stop and the
# removal run as a new session (setsid), in a unit of their own where systemd runs the cores, writing to a log.
detach_uninstall() {
    local log worker v setenv=()
    log=$(mktemp "${TMPDIR:-/tmp}/zookeepr-uninstall.XXXXXX")
    worker="exec >>$(printf %q "$log") 2>&1 </dev/null
$(declare -p data dest manifest config state purge bindir LINKS MANIFEST_NAME)
$(declare -f die note stop_core remove_links remove_files)
stop_core
remove_links
remove_files"
    for v in HOME PATH XDG_DATA_HOME XDG_STATE_HOME XDG_CONFIG_HOME XDG_RUNTIME_DIR; do
        [[ -z ${!v:-} ]] || setenv+=("--setenv=$v=${!v}")
    done
    note "stopping the core ends this terminal; the uninstall finishes on its own (log: $log)"
    # Ignored from before the fork: this script's exit hangs the terminal up before setsid may have run.
    trap '' HUP
    if ! { [[ -e ${XDG_RUNTIME_DIR:-/nonexistent}/systemd/private ]] && command -v systemd-run >/dev/null &&
        systemd-run --user --collect --quiet "${setenv[@]}" "$BASH" -c "$worker" >/dev/null 2>&1; }; then
        setsid "$BASH" -c "$worker" </dev/null >/dev/null 2>&1 &
    fi
}

# Everything but the links: the manifest's files, the app's login entry and, with --purge, the data.
remove_files() {
    local rel
    if [[ -f $manifest ]]; then
        while IFS= read -r rel; do
            [[ -n $rel && $rel != /* && $rel != *..* ]] || continue
            rm -f -- "$data/$rel"
            # Empty parents (an icon size directory, bin/, licenses/) go with the last file; data itself stays.
            rel=$(dirname "$rel")
            while [[ $rel != . && $rel != / ]]; do rmdir -- "$data/$rel" 2>/dev/null || break; rel=$(dirname "$rel"); done
        done <"$manifest"
        rm -f -- "$manifest"
    else
        note "no $MANIFEST_NAME in $dest: nothing of an installation to remove there"
    fi
    # The login entry the app wrote for itself (marker `X-Zookeepr-Managed=true`, AC-PKG-18) would start a deleted app.
    local autostart=$config/autostart/zookeepr.desktop
    if [[ -f $autostart ]] && grep -qx 'X-Zookeepr-Managed=true' "$autostart"; then
        rm -f -- "$autostart"
        note "removed $autostart"
    fi
    if ((purge)); then
        rm -rf -- "$dest" "$state/zookeepr" "$config/zookeepr"
        note "purged $dest, $state/zookeepr and $config/zookeepr"
    else
        rmdir -- "$dest" 2>/dev/null || true
        note "uninstalled; $dest/core, $state/zookeepr and $config/zookeepr are kept (--purge removes them)"
    fi
}

# Whether this runs in a terminal of the core `stop_core` stops. It names that core's socket (ZOOKEEPR_SOCKET), which
# is in the runtime dir, or in the state dir without one, wherever the core keeps its state. Its ZOOKEEPR_BIN_DIR is
# that of its state dir, or, from an older core, a versioned copy in $dest/core. Compared by identity (-ef): a trailing
# slash or a link spells the same file differently.
in_own_terminal() {
    [[ -n ${ZOOKEEPR_TERMINAL_ID:-} ]] || return 1
    local socket=${ZOOKEEPR_SOCKET:-} bin=${ZOOKEEPR_BIN_DIR:-} candidate
    for candidate in "${XDG_RUNTIME_DIR:-}/zookeepr/core.sock" "$state/zookeepr/run/core.sock"; do
        [[ $candidate == /*/zookeepr/*core.sock && -n $socket && ($socket == "$candidate" || $socket -ef $candidate) ]] &&
            return 0
    done
    [[ -n $bin && ($bin -ef $state/zookeepr/terminal-bin || $(dirname -- "$bin") -ef $dest/core) ]]
}

# The processes running this install's app, one an upgrade has replaced since too.
app_pids() {
    local app exe target
    app=$(readlink -f -- "$dest/bin/zookeepr-app") || return 0
    while IFS=$'\t' read -r exe target; do
        [[ $target == "$app" || $target == "$app (deleted)" ]] || continue
        exe=${exe#/proc/}
        echo "${exe%/exe}"
    done < <(find /proc/[0-9]*/exe -maxdepth 0 -printf '%p\t%l\n' 2>/dev/null)
}

# Whether an app of this install runs: this install's executable (whatever state dir it was given), or any app holding
# app.lock in this install's state dir.
app_runs() {
    [[ -z $(app_pids) ]] || return 0
    local lock=$state/zookeepr/app.lock
    [[ -f $lock ]] && command -v flock >/dev/null && ! flock -n "$lock" true
}

# The app starts a core the moment it loses one, which would also put the session hooks back: it quits before anything
# is stopped. There is no request to quit it, so only --force does (SIGTERM).
quit_app() {
    app_runs || return 0
    ((force)) || die "zookeepr is running: quit it from its tray icon, then run this again (or add --force to quit it)"
    local pid _
    for pid in $(app_pids); do kill "$pid" 2>/dev/null || true; done
    for _ in $(seq 50); do
        app_runs || { note "stopped zookeepr"; return 0; }
        sleep 0.1
    done
    die "zookeepr did not quit: quit it from its tray icon, then run this again; nothing was uninstalled"
}

do_uninstall() {
    local own=0
    if in_own_terminal; then own=1; fi
    if ((own && !force)); then
        die "uninstalling stops the core of this install, which ends the terminal it runs in ($ZOOKEEPR_TERMINAL_ID): run it outside zookeepr, or add --force"
    fi
    quit_app
    if ((own)); then
        detach_uninstall
        return
    fi
    stop_core
    remove_links
    remove_files
}

if ((uninstall)); then
    do_uninstall
    exit 0
fi

# ---- the source --------------------------------------------------------------------------------------------------

tmp=$(mktemp -d "${TMPDIR:-/tmp}/zookeepr-install.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT

script_dir=''
if [[ -n ${BASH_SOURCE[0]:-} && -f ${BASH_SOURCE[0]} ]]; then
    script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
fi

fetch() { # URL OUT
    if command -v curl >/dev/null 2>&1; then curl -fsSL --retry 2 -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then wget -q -O "$2" "$1"
    else die "downloading needs curl or wget"
    fi
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum -- "$1" | cut -d' ' -f1
    elif command -v shasum >/dev/null 2>&1; then shasum -a 256 -- "$1" | cut -d' ' -f1
    else die "no sha256sum or shasum to verify the archive with"
    fi
}

# verify ARCHIVE SUMS: SHA256SUMS has one `<hash>  <name>` line per release asset; ours is the one naming the archive.
verify() {
    local file=$1 sums=$2 name want got
    [[ -f $sums ]] || die "SHA256SUMS not found at $sums (download it beside the archive, or pass --checksums)"
    name=$(basename -- "$file")
    want=$(awk -v n="$name" '{ f = $2; sub(/^\*/, "", f); if (f == n) { print tolower($1); exit } }' "$sums")
    [[ -n $want ]] || die "SHA256SUMS lists no entry for $name"
    got=$(sha256_of "$file")
    [[ $got == "$want" ]] || die "SHA256 mismatch for $name: SHA256SUMS says $want, the file is $got; nothing was installed"
    note "SHA256 ok: $name"
}

# download [V]: the SHA256SUMS and tarball of release V, or of the latest release, whose SHA256SUMS names its tarball.
download() {
    local v=$1 base name
    base=${base_url:-${ZOOKEEPR_RELEASE_URL:-}}
    if [[ -z $base && -n $v ]]; then base=$RELEASES/download/v$v; elif [[ -z $base ]]; then base=$RELEASES/latest/download; fi
    if [[ -n $v ]]; then note "downloading zookeepr $v from $base"; else note "downloading the latest zookeepr from $base"; fi
    fetch "${base%/}/SHA256SUMS" "$tmp/SHA256SUMS" || die "cannot download SHA256SUMS from $base"
    name=zookeepr-$v-linux-x86_64.tar.gz
    if [[ -z $v ]]; then
        name=$(awk '{ f = $2; sub(/^\*/, "", f) } f ~ /^zookeepr-.+-linux-x86_64\.tar\.gz$/ { print f }' "$tmp/SHA256SUMS")
        [[ -n $name && $name != *$'\n'* ]] || die "SHA256SUMS at $base does not name one Linux tarball"
    fi
    archive=$tmp/$name
    fetch "${base%/}/$name" "$archive" || die "cannot download $name from $base"
    checksums=$tmp/SHA256SUMS
}

payload=''
if [[ -n $update ]]; then
    shopt -s nullglob
    found=("$update"/zookeepr-*-linux-x86_64.tar.gz)
    shopt -u nullglob
    ((${#found[@]} == 1)) || die "$update holds ${#found[@]} Linux tarballs, not one"
    archive=${found[0]}
    # Unpacked beside the download, not in a /tmp that may forbid running programs.
    rm -rf -- "$tmp"
    tmp=$(mktemp -d "$update/unpack.XXXXXX")
fi
if [[ -n $archive ]]; then
    [[ -f $archive ]] || die "archive $archive not found"
elif [[ -n $version ]]; then
    download "$version"
elif [[ -n $script_dir ]]; then
    shopt -s nullglob
    found=("$script_dir"/zookeepr-*-linux-x86_64.tar.gz)
    shopt -u nullglob
    if ((${#found[@]} > 1)); then die "several archives beside the script (${found[*]##*/}): pick one with --archive"; fi
    if ((${#found[@]} == 1)); then
        archive=${found[0]}
    elif [[ -x $script_dir/bin/zookeepr-app ]]; then
        # An unpacked release: its tarball, if it sits beside the folder under the folder's name, is what gets
        # verified and installed.
        if [[ -f $(dirname -- "$script_dir")/$(basename -- "$script_dir").tar.gz ]]; then
            archive=$(dirname -- "$script_dir")/$(basename -- "$script_dir").tar.gz
        else
            payload=$script_dir
            note "no archive beside the script or the folder: installing the extracted release in $script_dir without a checksum check"
        fi
    fi
fi
# Nothing local (`curl … | bash` has no script folder): a download.
if [[ -z $archive && -z $payload ]]; then
    version=${ZOOKEEPR_VERSION:-}
    download "${version#v}"
fi

if [[ -n $archive ]]; then
    verify "$archive" "${checksums:-$(dirname -- "$archive")/SHA256SUMS}"
    mkdir "$tmp/x"
    tar -xzf "$archive" -C "$tmp/x" --no-same-owner || die "cannot extract $archive"
    payload=$tmp/x
    if [[ ! -e $payload/bin/zookeepr-app ]]; then
        # A single top-level folder.
        top=("$payload"/*/)
        if ((${#top[@]} == 1)) && [[ -e ${top[0]}bin/zookeepr-app ]]; then payload=${top[0]%/}; fi
    fi
fi

for need in bin/zookeepr-app bin/zookeepr share/applications/zookeepr.desktop share/icons/hicolor; do
    [[ -e $payload/$need ]] || die "the release has no $need (is this a zookeepr linux tarball?)"
done

# A program that cannot start here (a library too old), or an app that cannot open its window on this display, would leave
# the user without one. `--smoke` shows the window for one frame and touches no state.
if [[ -n $update ]]; then
    for name in zookeepr-app zookeepr; do
        runs=$("$payload/bin/$name" --version 2>&1) || die "the new version does not run on this system: ${runs##*$'\n'}"
    done
    if [[ -n ${DISPLAY:-}${WAYLAND_DISPLAY:-} ]] && ! runs=$("$payload/bin/zookeepr-app" --smoke 2>&1); then
        runs=${runs#*smoke FAILED: }
        die "the new version cannot open its window on this system: ${runs%%$'\n'*}"
    fi
fi

# ---- install -----------------------------------------------------------------------------------------------------

# The value of an Exec line for the absolute path $1: double-quoted when it holds a character the Desktop Entry spec
# reserves. The few that would need escaping layers (quote, backtick, dollar, backslash, percent) are refused.
exec_quote() {
    case $1 in
        *[\"\`\$\\%]* | *$'\n'*) die "$1 holds a character a desktop entry cannot carry safely; set XDG_DATA_HOME to another path" ;;
    esac
    if [[ $1 =~ [[:space:]\'\<\>\~\|\&\;\*\?\#\(\)] ]]; then printf '"%s"' "$1"; else printf '%s' "$1"; fi
}

staged=$tmp/staged
: >"$staged"
swapping=0

# put MODE SRC REL: copy SRC beside $data/REL under a temp name. `swap_in` renames every copy into place once all are
# there, so a full disk leaves the installed version whole, and a running binary (ETXTBSY) is replaced, never overwritten.
put() {
    local mode=$1 src=$2 rel=$3 to=$data/$3
    mkdir -p -- "$(dirname -- "$to")"
    printf '%s\n' "$rel" >>"$staged"
    install -m "$mode" -- "$src" "$to.new.$$"
}

# Every replaced file keeps its old name beside it until all are in place.
swap_in() {
    local rel to
    while IFS= read -r rel; do
        to=$data/$rel
        [[ -e $to || -L $to ]] || continue
        ln -- "$to" "$to.old.$$" 2>/dev/null || cp -dp -- "$to" "$to.old.$$"
    done <"$staged"
    swapping=1
    while IFS= read -r rel; do mv -f -- "$data/$rel.new.$$" "$data/$rel"; done <"$staged"
    swapping=0
}

# Leaves no copies behind. After a swap that failed half way, first puts back what it replaced: the files whose copy is
# gone.
settle() {
    local rel to
    while IFS= read -r rel; do
        to=$data/$rel
        if ((swapping)) && [[ ! -e $to.new.$$ ]]; then
            if [[ ! -e $to.old.$$ && ! -L $to.old.$$ ]]; then
                rm -f -- "$to" || true
            elif ! mv -f -- "$to.old.$$" "$to"; then
                echo "install.sh: could not put $to back; it is in $to.old.$$" >&2
                continue
            fi
        fi
        rm -f -- "$to.new.$$" "$to.old.$$" || true
    done <"$staged"
}
trap 'settle; rm -rf -- "$tmp"' EXIT

put_tree() { # SRC_DIR REL_DIR: every regular file below SRC_DIR with mode 0644
    local f
    [[ -d $1 ]] || return 0
    while IFS= read -r -d '' f; do put 0644 "$f" "$2/${f#"$1"/}"; done < <(find "$1" -type f -print0 | sort -z)
}

# What the previous install put there; whatever the new release no longer ships is removed after the new files are in.
old=$tmp/old-manifest
if [[ -f $manifest ]]; then cp -- "$manifest" "$old"; else : >"$old"; fi

put 0755 "$payload/bin/zookeepr-app" zookeepr/bin/zookeepr-app
put 0755 "$payload/bin/zookeepr" zookeepr/bin/zookeepr
for doc in LICENSE THIRD-PARTY-NOTICES; do
    [[ ! -f $payload/$doc ]] || put 0644 "$payload/$doc" "zookeepr/$doc"
done
put_tree "$payload/licenses" zookeepr/licenses

# The desktop entry: the shipped file with Exec and TryExec made absolute.
app=$dest/bin/zookeepr-app
mkdir -p -- "$apps"
exec_line=Exec=$(exec_quote "$app")
while IFS= read -r line || [[ -n $line ]]; do
    case $line in
        Exec=*) printf '%s\n' "$exec_line" ;;
        TryExec=*) printf 'TryExec=%s\n' "$app" ;;
        *) printf '%s\n' "$line" ;;
    esac
done <"$payload/share/applications/zookeepr.desktop" >"$tmp/zookeepr.desktop"
put 0644 "$tmp/zookeepr.desktop" applications/zookeepr.desktop

# Icons: the hicolor tree as shipped (size directories and scalable).
put_tree "$payload/share/icons/hicolor" icons/hicolor

# The manifest goes in last: a failed install leaves the previous one (or none) behind.
cp -- "$staged" "$tmp/manifest"
put 0644 "$tmp/manifest" "zookeepr/$MANIFEST_NAME"
swap_in

# The new version is in: a leftover of the old one is no failure.
while IFS= read -r rel; do
    [[ -n $rel && $rel != /* && $rel != *..* ]] || continue
    grep -qxF -- "$rel" "$manifest" || rm -f -- "$data/$rel" || note "could not remove $data/$rel"
done <"$old"

if ((global)); then
    mkdir -p -- "$bindir"
    for name in "${LINKS[@]}"; do
        link=$bindir/$name
        if [[ -e $link || -L $link ]] && [[ ! -L $link || $(readlink "$link") != "$dest"/* ]]; then
            note "left $link: something that is not ours is there"
            continue
        fi
        ln -sfn -- "$dest/bin/$name" "$link"
    done
    case ":${PATH:-}:" in *":$bindir:"*) ;; *) note "$bindir is not on your PATH" ;; esac
fi

note "installed to $dest ($("$dest/bin/zookeepr" --version 2>/dev/null | head -n1 || true))"
((global)) || note "zookeepr is not on your PATH (it is inside zookeepr's own terminals); --global links it into $bindir"
note "start it from your application menu, or run $app"
