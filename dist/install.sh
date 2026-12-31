#!/usr/bin/env bash
# zookeepr installer for Linux (M5.B2, D55, AC-PKG-14/15). Per user: nothing is written outside the data directory
# (~/.local/share), except the links in ~/.local/bin; no file of your shell is changed; sudo is never used.
#
#   install.sh [--archive FILE] [--checksums FILE] [--version V [--base-url URL]] [--no-link]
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
# hicolor icons. ~/.local/bin/zookeepr and zookeepr-app are links to the programs, for every terminal: made where nothing
# else has the name, left out (and taken away again) with --no-link, which the app's updates remember. --global, which asked
# for them once, does nothing more. Every installed path is listed in
# <install dir>/.install-manifest, which --uninstall follows. --uninstall first stops this install's core and takes its
# agent setup (session hooks and skills) out of the harness configs; --purge (with --uninstall) also deletes the install dir completely, the
# state (~/.local/state/zookeepr) and the config (~/.config/zookeepr). A running zookeepr app would start the core
# again: --uninstall is refused until it has quit (tray icon, Quit), and with --force it quits the app itself. Run
# inside a terminal of this install, --uninstall would end that terminal with the core: it is refused there unless
# --force is given, and with --force the core stop and the removal finish detached from that terminal (a log in $TMPDIR
# says how).

# All of it is functions, `main` the first, and the last line calls it: a download that breaks off runs nothing.
main() {
set -euo pipefail
umask 022

RELEASES=https://github.com/MojangPlsFix/zookeepr/releases
MANIFEST_NAME=.install-manifest

die() { echo "install.sh: $*" >&2; exit 1; }
note() { echo "install.sh: $*"; }
usage() { sed -n '2,/^$/p' "${self:-/dev/null}" | sed '$d; s/^# \{0,1\}//'; }

archive='' checksums='' version='' base_url='' link=1 uninstall=0 purge=0 force=0 update=''
while (($#)); do
    case $1 in
        --archive) (($# > 1)) || die "$1 needs a value"; archive=$2; shift 2 ;;
        --checksums) (($# > 1)) || die "$1 needs a value"; checksums=$2; shift 2 ;;
        --version) (($# > 1)) || die "$1 needs a value"; version=${2#v}; shift 2 ;;
        --base-url) (($# > 1)) || die "$1 needs a value"; base_url=$2; shift 2 ;;
        --global) shift ;;
        --no-link) link=0; shift ;;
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
((link || !uninstall)) || die "--no-link does not go with --uninstall"
[[ -n ${HOME:-} && $HOME == /* ]] || die "HOME is not an absolute path"

data=${XDG_DATA_HOME:-}
[[ $data == /* ]] || data=$HOME/.local/share
dest=$data/zookeepr
manifest=$dest/$MANIFEST_NAME
apps=$data/applications
bindir=$HOME/.local/bin
state=${XDG_STATE_HOME:-}; [[ $state == /* ]] || state=$HOME/.local/state
config=${XDG_CONFIG_HOME:-}; [[ $config == /* ]] || config=$HOME/.config
LINKS=(zookeepr zookeepr-app)
NO_LINK=.no-link
if [[ -n $update && -e $dest/$NO_LINK ]]; then link=0; fi

# ---- uninstall ---------------------------------------------------------------------------------------------------

# A link is ours only while it still points into the install dir.
remove_links() {
    local name link target
    for name in "${LINKS[@]}"; do
        link=$bindir/$name
        [[ -L $link ]] || continue
        target=$(readlink "$link")
        case $target in
            "$dest"/*) rm -f -- "${link:?}"; note "removed $link" ;;
            *) note "left $link (it points to $target)" ;;
        esac
    done
}

# The programs' names for every terminal. The programs are in place already: a link that cannot be made is no failure.
make_links() {
    local name to
    mkdir -p -- "$bindir" || { note "could not make $bindir"; return 0; }
    for name in "${LINKS[@]}"; do
        to=$bindir/$name
        if [[ -e $to || -L $to ]] && [[ ! -L $to || $(readlink "$to") != "$dest"/* ]]; then
            note "left $to: something that is not ours is there"
            continue
        fi
        ln -sfn -- "$dest/bin/$name" "$to" || note "could not make $to"
    done
}

# Where your shell does not look into the folder of the links, the line that changes that. Nothing here writes it for you.
tell_path() {
    local shell=${SHELL:-/bin/sh} path file line="export PATH=\"\$HOME/.local/bin:\$PATH\""
    if [[ ":${PATH:-}:" == *":$bindir:"* ]]; then return 0; fi
    # Some systems (Ubuntu) look there from the next login on, now that the folder exists.
    path=$(timeout 5 "$shell" -lc 'printenv PATH' 2>/dev/null </dev/null | tail -n 1) || path=
    if [[ ":$path:" == *":$bindir:"* ]]; then
        note "zookeepr is a command in every terminal once you have signed in again"
        return 0
    fi
    case ${shell##*/} in
        bash) file=~/.bashrc ;;
        zsh) file=~/.zshrc ;;
        fish) file=~/.config/fish/config.fish line='fish_add_path ~/.local/bin' ;;
        *) file=~/.profile ;;
    esac
    note "your shell does not look for programs in $bindir; to type zookeepr in every terminal, add this line to $file:"
    note "    $line"
}

# Stops this install's core and removes its agent setup (session hooks and skills); never those of the terminal this runs in (a dev instance's,
# for one).
stop_core() {
    [[ -x $dest/bin/zookeepr ]] || return 0
    local cli=(env -u ZOOKEEPR_SOCKET -u ZOOKEEPR_TERMINAL_ID -u ZOOKEEPR_ENV -u ZOOKEEPR_BIN_DIR -u ZOOKEEPR_HOME
        -u ZOOKEEPR_STATE_DIR "$dest/bin/zookeepr") said code=0
    said=$("${cli[@]}" core stop --no-resume 2>&1) || code=$?
    # A program from before 0.1.0-alpha.6 does not know the flag; its plain stop ends everything for good.
    if ((code == 2)); then
        code=0
        said=$("${cli[@]}" core stop 2>&1) || code=$?
    fi
    if ((code)) && [[ $said != *'no core is running'* ]]; then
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
$(declare -f die note installed stop_core remove_links remove_files purge_folders ours usual clear_out drop)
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
            installed "$rel" || continue
            rm -f -- "${data:?}/$rel"
            # Empty parents (an icon size directory, bin/, licenses/) go with the last file; data itself stays.
            rel=$(dirname "$rel")
            while [[ $rel != . && $rel != / ]]; do rmdir -- "$data/$rel" 2>/dev/null || break; rel=$(dirname "$rel"); done
        done <"$manifest"
        rm -f -- "${manifest:?}"
    else
        note "no $MANIFEST_NAME in $dest: nothing of an installation to remove there"
    fi
    # The login entry the app wrote for itself (marker `X-Zookeepr-Managed=true`, AC-PKG-18) would start a deleted app.
    local autostart=$config/autostart/zookeepr.desktop
    if [[ -f $autostart ]] && grep -qx 'X-Zookeepr-Managed=true' "$autostart"; then
        # The app notes there that it made the folder.
        local made=0
        if grep -qx 'X-Zookeepr-Made-Folder=true' "$autostart"; then made=1; fi
        rm -f -- "${autostart:?}"
        note "removed $autostart"
        if ((made)); then rmdir -- "${autostart%/*}" 2>/dev/null || true; fi
    fi
    if ((purge)); then
        purge_folders
    else
        rmdir -- "$dest" 2>/dev/null || true
        note "uninstalled; $dest/core, $state/zookeepr and $config/zookeepr are kept (--purge removes them)"
    fi
}

# The state, the config and the install dir go, that one last: until then a purge that broke off can be repeated. One
# that a link or an XDG variable put elsewhere loses what is zookeepr's: files of the user's in it stay. The core keeps its
# copies in ~/.local/share also when XDG_DATA_HOME leads elsewhere; an installation of its own there stays.
purge_folders() {
    local folder kept=0 folders=("$state/zookeepr" "$config/zookeepr")
    [[ ${XDG_RUNTIME_DIR:-} != /* ]] || folders+=("${XDG_RUNTIME_DIR%/}/zookeepr")
    if [[ ! -e $HOME/.local/share/zookeepr/$MANIFEST_NAME ]]; then folders+=("$HOME/.local/share/zookeepr"); fi
    for folder in "${folders[@]}" "$dest"; do
        [[ -e $folder || -L $folder ]] || continue
        if ! clear_out "$folder" || [[ -L $folder ]] || { usual "$folder" && [[ -e $folder ]]; }; then
            echo "install.sh: $folder could not be deleted" >&2
            kept=1
        elif [[ -e $folder ]]; then
            note "purged $folder of zookeepr's files; it holds others, which stay"
        else
            note "purged $folder"
        fi
    done
    ((!kept)) || die "not everything was purged"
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

# ---- the system --------------------------------------------------------------------------------------------------

[[ -n $update ]] || check_system

# ---- the source --------------------------------------------------------------------------------------------------

tmp=$(mktemp -d "${TMPDIR:-/tmp}/zookeepr-install.XXXXXX")
trap drop_tmp EXIT

script_dir=''
if [[ -n ${self:-} && -f $self ]]; then
    script_dir=$(cd "$(dirname "$self")" && pwd)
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
    drop_tmp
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

# `--smoke` shows the window for one frame and touches no state. An update to a version that does not run or show its window
# here would leave the user without one, so it ends. A first install goes on and says at its end what the window lacks: a
# library or a driver may come later, and the display may be none of this computer's. Only a `zookeepr` that does not run
# ends it, since nothing works then. A /tmp that forbids running programs (126) says nothing about the installed ones.
lacks=
code=0
runs=$("$payload/bin/zookeepr" --version 2>&1) || code=$?
if ((code)) && [[ -n $update || $code != 126 ]]; then
    die "${update:+the new version of }zookeepr does not run on this system: ${runs##*$'\n'}"
fi
code=0
runs=$("$payload/bin/zookeepr-app" --version 2>&1) || code=$?
if ((code)) && [[ -n $update || $code != 126 ]]; then
    lacks=$(missing_library "${runs##*$'\n'}")
    [[ -z $update ]] || die "the new version does not run on this system: $lacks"
fi
if ((!code)) && [[ -n ${DISPLAY:-}${WAYLAND_DISPLAY:-} ]] && ! runs=$("$payload/bin/zookeepr-app" --smoke 2>&1); then
    if [[ $runs == *'smoke FAILED: '* ]]; then
        runs=${runs#*smoke FAILED: } lacks="${runs%%$'\n'*}; $DRIVER"
    else
        # It ended before it could look: nothing answers there.
        lacks="the display ${WAYLAND_DISPLAY:-$DISPLAY} cannot be reached; start zookeepr from a terminal on your desktop"
    fi
    [[ -z $update ]] || die "the new version cannot open its window on this system: $lacks"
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
                rm -f -- "${to:?}" || true
            elif ! mv -f -- "$to.old.$$" "$to"; then
                echo "install.sh: could not put $to back; it is in $to.old.$$" >&2
                continue
            fi
        fi
        rm -f -- "${to:?}.new.$$" "${to:?}.old.$$" || true
    done <"$staged"
}
trap 'settle; drop_tmp' EXIT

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

((link)) || put 0644 /dev/null "zookeepr/$NO_LINK"

# The manifest goes in last: a failed install leaves the previous one (or none) behind.
cp -- "$staged" "$tmp/manifest"
put 0644 "$tmp/manifest" "zookeepr/$MANIFEST_NAME"
swap_in

# The new version is in: a leftover of the old one is no failure.
while IFS= read -r rel; do
    installed "$rel" || continue
    grep -qxF -- "$rel" "${manifest:?}" || rm -f -- "${data:?}/$rel" || note "could not remove $data/$rel"
done <"$old"

if ((link)); then make_links; else remove_links; fi

note "installed to $dest ($("$dest/bin/zookeepr" --version 2>/dev/null | head -n1 || true))"
if ((!link)); then
    note "zookeepr is a command only in zookeepr's own terminals (--no-link)"
elif [[ -z $update ]]; then
    tell_path
fi
if app_runs; then
    note "zookeepr is running: quit and start it again to use the new version"
elif [[ -n $lacks ]]; then
    note "zookeepr is installed, but its window does not open here yet: $lacks"
else
    note "start it from your application menu, or run $app"
fi
}

# Ends the install, before anything is downloaded, where zookeepr cannot run: what is missing and what to do.
check_system() {
    local system machine libc
    system=$(uname -s) machine=$(uname -m)
    case $system in
        Linux) ;;
        Darwin) die "there is no zookeepr for macOS yet, only for Windows and Linux; nothing was installed" ;;
        MINGW* | MSYS* | CYGWIN*)
            die "this installer is for Linux; on Windows run this in PowerShell: irm $RELEASES/latest/download/install.ps1 | iex" ;;
        *) die "there is no zookeepr for $system, only for Windows and Linux; nothing was installed" ;;
    esac
    case $machine in
        x86_64 | amd64) ;;
        *) die "this computer has a processor of another kind ($machine); zookeepr needs a 64-bit Intel or AMD one (x86_64); nothing was installed" ;;
    esac
    # "glibc 2.39"; a system without glibc (Alpine) has no answer.
    libc=$(getconf GNU_LIBC_VERSION 2>/dev/null) || libc=
    [[ $libc =~ ^glibc\ ([0-9]+)\.([0-9]+) ]] ||
        die "zookeepr needs a Linux with glibc, such as Ubuntu, Debian or Fedora; this one has another C library; nothing was installed"
    ((BASH_REMATCH[1] > 2 || (BASH_REMATCH[1] == 2 && BASH_REMATCH[2] >= 35))) ||
        die "this Linux is too old for zookeepr (it has $libc, and 2.35 is needed): update it to Ubuntu 22.04, Debian 12 or newer, then run this again"
}

# What ci/runtime-packages.txt lists, and a Vulkan driver.
PACKAGES='libxcb1 libxkbcommon0 libxkbcommon-x11-0 libvulkan1 libegl1 libwayland-client0 libwayland-egl1 mesa-vulkan-drivers'
DRIVER="it needs a graphics driver with Vulkan (on Ubuntu and Debian: sudo apt install $PACKAGES)"

# $1, the loader's line about a program that did not start, in words when a library is missing.
missing_library() {
    local lib=${1#*loading shared libraries: }
    if [[ $lib == "$1" || $lib != *'cannot open shared object file'* ]]; then
        printf '%s' "$1"
    else
        printf '%s' "the library ${lib%%:*} is missing; install it (on Ubuntu and Debian: sudo apt install $PACKAGES)"
    fi
}

# Whether $1, a line of a manifest, is a file that this script installs below the data directory.
installed() {
    case $1 in
        *..*) return 1 ;;
        zookeepr/core/*) return 1 ;;
        zookeepr/?* | applications/zookeepr.desktop | icons/hicolor/*/apps/zookeepr.*) ;;
        *) return 1 ;;
    esac
}

# Deletes the folder this run unpacks in, and never another.
drop_tmp() {
    case ${tmp:?} in */zookeepr-install.?????? | */unpack.??????) rm -rf -- "$tmp" ;; esac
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

self=${BASH_SOURCE[0]:-} main "$@"
