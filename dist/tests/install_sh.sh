#!/usr/bin/env bash
# dist/install.sh against a fake release tarball (AC-PKG-14, AC-PKG-15, AC-PKG-25, AC-PKG-28, AC-PKG-31, AC-PKG-33): checksum refusal, layout,
# desktop entry, no write outside the data directory but the links, upgrade, uninstall and the piped one-line install.
# Every case runs under a throwaway HOME; downloads come from a local directory (ZOOKEEPR_RELEASE_URL, `zk_release`),
# never the network. `desktop-file-validate` is used when installed (CI_REQUIRE_DESKTOP_VALIDATE=1 makes its absence an
# error).
# Run: dist/tests/install_sh.sh [case…]   (`just installers-check`)
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
installer=$root/dist/install.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
bad() { echo "install_sh: FAIL: $case_name: $*" >&2; fail=1; }

# A fake release: the tarball layout of AC-PKG-04 with stub binaries.
ver=0.0.1
tree_name=zookeepr-$ver-linux-x86_64   # the one top-level folder of the tarball
make_release() { # DIR [VERSION-LABEL] [EXTRA-FILE]
    local d=$1 label=${2:-v1} t
    t=$d/$tree_name
    rm -rf "$d"
    mkdir -p "$t/bin" "$t/share/applications" "$t/licenses"
    printf '#!/bin/sh\necho "zookeepr-app %s"\n' "$label" >"$t/bin/zookeepr-app"
    printf '#!/bin/sh\necho "zookeepr %s"\n' "$label" >"$t/bin/zookeepr"
    chmod 0755 "$t/bin/"*
    cp "$root/dist/zookeepr.desktop" "$t/share/applications/"
    for s in 16x16 24x24 32x32 48x48 64x64 128x128 256x256; do
        mkdir -p "$t/share/icons/hicolor/$s/apps"
        printf 'png-%s' "$s" >"$t/share/icons/hicolor/$s/apps/zookeepr.png"
    done
    mkdir -p "$t/share/icons/hicolor/scalable/apps"
    printf '<svg/>' >"$t/share/icons/hicolor/scalable/apps/zookeepr.svg"
    echo licence >"$t/LICENSE"; echo notices >"$t/THIRD-PARTY-NOTICES"; echo mit >"$t/licenses/MIT.txt"
    [[ -z ${3:-} ]] || echo extra >"$t/$3"
    cp "$installer" "$t/install.sh"
    cp "$installer" "$d/install.sh"
    tar -czf "$d/zookeepr-$ver-linux-x86_64.tar.gz" -C "$d" "$tree_name"
    (cd "$d" && sha256sum "zookeepr-$ver-linux-x86_64.tar.gz" >SHA256SUMS)
}

# A fresh HOME with sentinel dotfiles; the stub sudo records any call.
new_home() {
    home=$work/home-$case_name
    rm -rf "$home"; mkdir -p "$home/bin-stub"
    echo 'export A=1' >"$home/.bashrc"; echo 'export B=2' >"$home/.profile"
    printf '#!/bin/sh\necho "$@" >>"%s/sudo.log"\nexit 1\n' "$home" >"$home/bin-stub/sudo"
    chmod +x "$home/bin-stub/sudo"
}
run() { # args… (HOME and XDG vars isolated; $zk_release and $zk_version set the download variables, $zk_display DISPLAY)
    env -i HOME="$home" PATH="$home/bin-stub:/usr/bin:/bin" TMPDIR="$work" \
        ZOOKEEPR_RELEASE_URL="${zk_release:-file://$work/no-release}" ${zk_version:+ZOOKEEPR_VERSION="$zk_version"} \
        ${zk_display:+DISPLAY="$zk_display"} bash "$@"
}
# snapshot of everything under HOME outside .local/share (paths, modes, content hashes)
outside() {
    (cd "$home" && find . -path ./.local/share -prune -o -path ./bin-stub -prune -o -path ./sudo.log -prune -o ! -path ./.local \
        -printf '%p %m %y %s\n' | awk '$3 == "d" { $4 = "" } { print }' | sort
     find . -path ./.local/share -prune -o -type f ! -path './bin-stub/*' ! -name sudo.log -print0 | sort -z | xargs -0 sha256sum)
}
share=.local/share

tamper() { # FILE: invert one byte in the middle
    local f=$1 n b
    n=$(( $(stat -c %s "$f") / 2 ))
    b=$(od -An -tu1 -j "$n" -N1 "$f")
    # shellcheck disable=SC2059
    printf "$(printf '\\x%02x' $(( (b ^ 255) & 255 )))" | dd of="$f" bs=1 seek="$n" conv=notrunc status=none
}

validate_desktop() {
    if command -v desktop-file-validate >/dev/null 2>&1; then
        desktop-file-validate "$1" || bad "desktop-file-validate rejects $1"
    elif [[ ${CI_REQUIRE_DESKTOP_VALIDATE:-} == 1 ]]; then
        bad "desktop-file-validate is not installed"
    else
        echo "install_sh: note: desktop-file-validate not installed, skipped" >&2
    fi
}

case_rejects_checksum_mismatch() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name before out rc
    tamper "$rel/zookeepr-$ver-linux-x86_64.tar.gz"
    before=$(outside)
    set +e; out=$(run "$rel/install.sh" 2>&1); rc=$?; set -e
    ((rc != 0)) || bad "installed a tampered tarball: $out"
    grep -q 'SHA256' <<<"$out" || bad "message names no SHA256: $out"
    [[ ! -e $home/$share/zookeepr && ! -e $home/$share/applications ]] || bad "something was installed"
    [[ $(outside) == "$before" ]] || bad "files outside the data dir changed"
    # No entry for the archive, and a missing SHA256SUMS, refuse as well.
    : >"$rel/SHA256SUMS"
    run "$rel/install.sh" >/dev/null 2>&1 && bad "installed without an entry in SHA256SUMS"
    rm "$rel/SHA256SUMS"
    run "$rel/install.sh" >/dev/null 2>&1 && bad "installed without SHA256SUMS"
    [[ ! -e $home/$share/zookeepr ]] || bad "something was installed without a checksum"
}

case_layout_desktop_entry_no_outside_writes() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name before d=$home/$share s
    before=$(outside)
    run "$rel/install.sh" >"$work/out-$case_name" 2>&1 || { bad "install failed: $(cat "$work/out-$case_name")"; return; }
    for f in bin/zookeepr-app bin/zookeepr; do
        [[ -x $d/zookeepr/$f && $(stat -c %a "$d/zookeepr/$f") == 755 ]] || bad "$f is not installed 0755"
    done
    for f in LICENSE THIRD-PARTY-NOTICES licenses/MIT.txt; do [[ -f $d/zookeepr/$f ]] || bad "$f missing"; done
    local desk=$d/applications/zookeepr.desktop
    [[ -f $desk ]] || { bad "no desktop file"; return; }
    grep -qx "Exec=$d/zookeepr/bin/zookeepr-app" "$desk" || bad "Exec is not the absolute app path: $(grep ^Exec "$desk")"
    grep -qx 'Icon=zookeepr' "$desk" || bad "Icon"
    grep -qx 'Terminal=false' "$desk" || bad "Terminal"
    validate_desktop "$desk"
    for s in 16x16 24x24 32x32 48x48 64x64 128x128 256x256; do
        [[ -f $d/icons/hicolor/$s/apps/zookeepr.png ]] || bad "icon $s"
    done
    [[ -f $d/icons/hicolor/scalable/apps/zookeepr.svg ]] || bad "scalable icon"
    [[ $(ls -A "$home/.local/bin") == $'zookeepr\nzookeepr-app' ]] || bad "more than the links in ~/.local/bin"
    rm -r "$home/.local/bin"
    [[ $(outside) == "$before" ]] || bad "files outside the data dir changed"
    [[ ! -e $home/sudo.log ]] || bad "sudo was invoked"
    if compgen -G "$work/zookeepr-install.*" >/dev/null; then bad "temp dir left behind"; fi
}

case_says_where_the_shell_does_not_look() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name out dotfiles shell file line
    dotfiles=$(cat "$home/.bashrc" "$home/.profile")
    while IFS='|' read -r shell file line; do
        out=$(run_in "$shell" "$rel/install.sh" 2>&1) || bad "install failed: $out"
        [[ $out == *"add this line to $home/$file:"*"$line"* ]] || bad "$shell: $out"
    done <<'EOF'
/bin/bash|.bashrc|export PATH="$HOME/.local/bin:$PATH"
/nowhere/zsh|.zshrc|export PATH="$HOME/.local/bin:$PATH"
/nowhere/fish|.config/fish/config.fish|fish_add_path ~/.local/bin
EOF
    [[ $(cat "$home/.bashrc" "$home/.profile") == "$dotfiles" && ! -e $home/.zshrc && ! -e $home/.config ]] || bad "changed a file of the shell"
    # As on Ubuntu, whose login looks there once the folder exists: nothing to add.
    # shellcheck disable=SC2016
    echo 'if [ -d "$HOME/.local/bin" ]; then PATH="$HOME/.local/bin:$PATH"; fi' >>"$home/.profile"
    rm -r "$home/.local/bin"
    out=$(run_in /bin/bash "$rel/install.sh" 2>&1) || bad "install failed: $out"
    [[ $out == *'once you have signed in again'* && $out != *'add this line'* ]] || bad "a login that looks there: $out"
    [[ $(env -i HOME="$home" PATH=/usr/bin:/bin bash -lc zookeepr) == 'zookeepr v1' ]] || bad "a login shell does not find zookeepr"
    # And where it looks there already.
    out=$(env -i HOME="$home" PATH="$home/.local/bin:/usr/bin:/bin" TMPDIR="$work" bash "$rel/install.sh" 2>&1)
    [[ $out != *'add this line'* && $out != *'signed in'* ]] || bad "a PATH that has the folder: $out"
}
run_in() { SHELL_IS=$1; shift; env -i HOME="$home" SHELL="$SHELL_IS" PATH="$home/bin-stub:/usr/bin:/bin" TMPDIR="$work" bash "$@"; }

case_no_link_is_remembered() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name b=$home/.local/bin dir=$work/up-$case_name
    run "$rel/install.sh" --no-link >/dev/null 2>&1 || { bad "install --no-link failed"; return; }
    [[ ! -e $b ]] || bad "--no-link made links"
    update() {
        rm -rf "$dir"; make_release "$dir" v2; rm -rf "${dir:?}/$tree_name"
        run "$dir/install.sh" --update "$dir" >/dev/null 2>&1 || bad "update failed"
    }
    update
    [[ ! -e $b ]] || bad "an update made links after --no-link"
    # A plain install makes them, --no-link takes them away again, and only them.
    run "$rel/install.sh" >/dev/null 2>&1 || bad "install failed"
    [[ -L $b/zookeepr && -L $b/zookeepr-app ]] || bad "a plain install made no links"
    rm "$b/zookeepr-app"; echo mine >"$b/zookeepr-app"
    run "$rel/install.sh" --no-link >/dev/null 2>&1 || bad "install --no-link failed"
    [[ ! -L $b/zookeepr && $(cat "$b/zookeepr-app") == mine ]] || bad "--no-link: $(ls -l "$b")"
    # An update of an install that never said (0.1.0-alpha.7) brings them.
    rm -r "$b"; rm "$home/$share/zookeepr/.no-link"
    update
    [[ -L $b/zookeepr ]] || bad "an update from an older version made no links"
    run "$rel/install.sh" --uninstall --no-link >/dev/null 2>&1 && bad "--uninstall --no-link was accepted"
    run "$rel/install.sh" --no-link >/dev/null 2>&1
    run "$rel/install.sh" --uninstall >/dev/null 2>&1 || bad "uninstall failed"
    [[ ! -e $home/$share/zookeepr ]] || bad "uninstall left $(find "$home/$share/zookeepr")"
}

case_links_by_default() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name d=$home/$share/zookeepr b=$home/.local/bin
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    run "$rel/install.sh" --global >/dev/null 2>&1 || { bad "a second install, with the --global of old, failed"; return; }
    for n in zookeepr zookeepr-app; do
        [[ -L $b/$n && $(readlink "$b/$n") == "$d/bin/$n" ]] || bad "$n is not a link to the installed binary"
    done
    [[ $("$b/zookeepr") == "zookeepr v1" ]] || bad "the link does not run the binary"
    run "$rel/install.sh" --uninstall >/dev/null 2>&1 || bad "uninstall failed"
    [[ ! -e $b/zookeepr && ! -L $b/zookeepr && ! -L $b/zookeepr-app ]] || bad "uninstall left links"
    [[ ! -e $d ]] || bad "uninstall left $d: $(find "$d")"
    [[ ! -e $home/$share/applications/zookeepr.desktop && ! -e $home/$share/icons ]] || bad "uninstall left desktop entry or icons"
    # A foreign file or a foreign link is left alone on install and on uninstall.
    mkdir -p "$b"; echo mine >"$b/zookeepr"; ln -s /etc/hostname "$b/zookeepr-app"
    run "$rel/install.sh" >/dev/null 2>&1 || bad "install next to foreign files failed"
    [[ $(cat "$b/zookeepr") == mine && $(readlink "$b/zookeepr-app") == /etc/hostname ]] || bad "install touched foreign files"
    run "$rel/install.sh" --uninstall >/dev/null 2>&1
    [[ $(cat "$b/zookeepr") == mine && $(readlink "$b/zookeepr-app") == /etc/hostname ]] || bad "uninstall touched foreign files"
}

case_upgrade_keeps_core_and_drops_stale() {
    new_home
    local rel1=$work/rel1-$case_name rel2=$work/rel2-$case_name d=$home/$share/zookeepr
    make_release "$rel1" v1
    run "$rel1/install.sh" >/dev/null 2>&1 || { bad "install 1 failed"; return; }
    mkdir -p "$d/core/0.0.1-abcd1234"; echo core >"$d/core/0.0.1-abcd1234/zookeepr"
    # The tarball of the next release: its binary replaces the old by rename (a running one is never overwritten).
    make_release "$rel2" v2
    local ino; ino=$(stat -c %i "$d/bin/zookeepr")
    run "$rel2/install.sh" >/dev/null 2>&1 || { bad "upgrade failed"; return; }
    [[ $("$d/bin/zookeepr") == "zookeepr v2" ]] || bad "binary not upgraded"
    [[ $(stat -c %i "$d/bin/zookeepr") != "$ino" ]] || bad "binary overwritten in place"
    [[ $(cat "$d/core/0.0.1-abcd1234/zookeepr") == core ]] || bad "upgrade touched core/"
    run "$rel2/install.sh" --uninstall >/dev/null 2>&1
    [[ $(cat "$d/core/0.0.1-abcd1234/zookeepr") == core ]] || bad "uninstall removed core/"
    [[ ! -e $d/bin ]] || bad "uninstall left bin/"
}

case_stale_file_dropped_on_upgrade() {
    new_home
    local rel1=$work/rel1-$case_name rel2=$work/rel2-$case_name d=$home/$share/zookeepr
    make_release "$rel1" v1
    mkdir -p "$rel1/$tree_name/licenses"; echo old >"$rel1/$tree_name/licenses/OLD.txt"
    tar -czf "$rel1/zookeepr-$ver-linux-x86_64.tar.gz" -C "$rel1" "$tree_name"
    (cd "$rel1" && sha256sum "zookeepr-$ver-linux-x86_64.tar.gz" >SHA256SUMS)
    run "$rel1/install.sh" >/dev/null 2>&1 || { bad "install 1 failed"; return; }
    [[ -f $d/licenses/OLD.txt ]] || bad "setup: OLD.txt missing"
    make_release "$rel2" v2
    run "$rel2/install.sh" >/dev/null 2>&1 || { bad "upgrade failed"; return; }
    [[ ! -e $d/licenses/OLD.txt && -f $d/licenses/MIT.txt ]] || bad "stale licence file kept or new one missing"
}

case_home_with_spaces() {
    new_home; make_release "$work/rel-$case_name"
    local h="$work/ho me-$case_name"
    rm -rf "$h"; mkdir -p "$h"; home=$h
    run "$work/rel-$case_name/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    grep -qx "Exec=\"$h/$share/zookeepr/bin/zookeepr-app\"" "$h/$share/applications/zookeepr.desktop" || bad "Exec not quoted: $(grep ^Exec "$h/$share/applications/zookeepr.desktop")"
    validate_desktop "$h/$share/applications/zookeepr.desktop"
}

case_sources_extracted_tree_and_download() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name out unp
    # The unpacked tarball (`tar xzf` makes the folder) with the tarball and SHA256SUMS beside it: the tarball is
    # verified and installed; tampered, it is refused.
    unp=$work/unp-$case_name; mkdir -p "$unp"
    cp "$rel/zookeepr-$ver-linux-x86_64.tar.gz" "$rel/SHA256SUMS" "$unp/"
    tar -xzf "$unp/zookeepr-$ver-linux-x86_64.tar.gz" -C "$unp"
    out=$(run "$unp/$tree_name/install.sh" 2>&1) || { bad "install from the unpacked folder failed: $out"; return; }
    grep -q 'SHA256 ok' <<<"$out" || bad "the tarball beside the folder was not verified: $out"
    [[ $("$home/$share/zookeepr/bin/zookeepr") == "zookeepr v1" ]] || bad "unpacked-folder install did not install"
    run "$unp/$tree_name/install.sh" --uninstall >/dev/null 2>&1
    tamper "$unp/zookeepr-$ver-linux-x86_64.tar.gz"
    out=$(run "$unp/$tree_name/install.sh" 2>&1) && bad "installed with a tampered tarball beside the folder"
    grep -q SHA256 <<<"$out" || bad "tampered tarball beside the folder: $out"
    [[ ! -e $home/$share/zookeepr/bin ]] || bad "tampered tarball beside the folder installed"
    # A bare unpacked folder: installs it, saying that nothing was verified.
    rm "$unp/zookeepr-$ver-linux-x86_64.tar.gz" "$unp/SHA256SUMS"
    out=$(run "$unp/$tree_name/install.sh" 2>&1) || { bad "install from the bare folder failed: $out"; return; }
    grep -q 'without a checksum' <<<"$out" || bad "no notice about the missing checksum"
    [[ $("$home/$share/zookeepr/bin/zookeepr") == "zookeepr v1" ]] || bad "bare-folder install did not install"
    run "$unp/$tree_name/install.sh" --uninstall >/dev/null 2>&1
    # --version with a local base URL: downloads the archive and SHA256SUMS, verifies.
    run "$rel/install.sh" --version "v$ver" --base-url "file://$rel" >/dev/null 2>&1 || bad "download install failed"
    [[ -x $home/$share/zookeepr/bin/zookeepr ]] || bad "download install installed nothing"
    run "$rel/install.sh" --uninstall >/dev/null 2>&1
    tamper "$rel/zookeepr-$ver-linux-x86_64.tar.gz"
    out=$(run "$rel/install.sh" --version "$ver" --base-url "file://$rel" 2>&1) && bad "installed a tampered download"
    grep -q SHA256 <<<"$out" || bad "download mismatch message: $out"
    [[ ! -e $home/$share/zookeepr/bin ]] || bad "tampered download installed"
    # Nothing to install from: usage error.
    mkdir "$work/empty-$case_name"; cp "$installer" "$work/empty-$case_name/"
    run "$work/empty-$case_name/install.sh" >/dev/null 2>&1 && bad "installed from nothing"
}

# `curl … | bash`: no script folder, so the latest release's SHA256SUMS names the tarball, which is verified and
# installed; ZOOKEEPR_VERSION picks one; a tampered download installs nothing.
case_piped_one_line_install() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name out
    out=$(zk_release=file://$rel run -s <"$installer" 2>&1) || { bad "piped install failed: $out"; return; }
    grep -q "SHA256 ok: zookeepr-$ver-linux-x86_64.tar.gz" <<<"$out" || bad "the latest tarball was not verified: $out"
    [[ $("$home/$share/zookeepr/bin/zookeepr") == "zookeepr v1" ]] || bad "piped install did not install"
    run "$rel/install.sh" --uninstall >/dev/null 2>&1
    out=$(zk_release=file://$rel zk_version=9.9.9 run -s <"$installer" 2>&1) && bad "installed a missing version"
    grep -q "zookeepr-9.9.9-linux-x86_64.tar.gz" <<<"$out" || bad "missing version message: $out"
    out=$(zk_release=file://$rel zk_version=v$ver run -s <"$installer" 2>&1) || bad "ZOOKEEPR_VERSION install failed: $out"
    run "$rel/install.sh" --uninstall >/dev/null 2>&1
    tamper "$rel/zookeepr-$ver-linux-x86_64.tar.gz"
    out=$(zk_release=file://$rel run -s <"$installer" 2>&1) && bad "installed a tampered latest tarball"
    grep -q SHA256 <<<"$out" || bad "tampered latest tarball: $out"
    [[ ! -e $home/$share/zookeepr/bin ]] || bad "tampered latest tarball installed"
}

# What the app's "Update now" runs (AC-PKG-31): the release in a folder replaces the installed one under the running app,
# or nothing at all.
# AC-PKG-33: where zookeepr cannot run, one sentence says why, and nothing is written.
case_says_what_the_system_lacks() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name out before
    stub() { printf '#!/bin/sh\n%s\n' "$2" >"$home/bin-stub/$1"; chmod +x "$home/bin-stub/$1"; }
    system() { stub uname "case \$1 in -s) echo '$1' ;; *) echo '$2' ;; esac"; stub getconf "$3"; }
    refused() { # PATTERN…
        local want
        before=$(cd "$home" && find . | sort)
        out=$(run "$rel/install.sh" 2>&1) && bad "installed in spite of: $*"
        for want in "$@"; do grep -q -- "$want" <<<"$out" || bad "it does not say '$want': $out"; done
        [[ $(grep -c . <<<"$out") -le 2 ]] || bad "more than a sentence: $out"
        [[ $(cd "$home" && find . | sort) == "$before" ]] || bad "$1: something was written"
    }
    system Darwin arm64 'exit 1'; refused 'no zookeepr for macOS'
    system MINGW64_NT-10.0 x86_64 'exit 1'; refused 'in PowerShell: irm https.*install.ps1 | iex'
    system FreeBSD amd64 'exit 1'; refused 'no zookeepr for FreeBSD'
    system Linux aarch64 'echo glibc 2.39'; refused '(aarch64)' 'x86_64'
    system Linux x86_64 'exit 1'; refused 'needs a Linux with glibc'
    system Linux x86_64 'echo glibc 2.34'; refused 'too old' 'glibc 2.34' 'Ubuntu 22.04'
    # What may still come, a library or a driver, is said in the end: zookeepr is installed.
    lacks() { # PATTERN…: of the last line
        local want
        rm -rf "${home:?}/$share"
        out=$(run "$rel/install.sh" 2>&1) || bad "refused: $out"
        [[ -x $home/$share/zookeepr/bin/zookeepr-app ]] || bad "$1: not installed"
        for want in "$@"; do tail -n1 <<<"$out" | grep -q -- "$want" || bad "it does not end with '$want': $out"; done
    }
    system Linux x86_64 'echo glibc 2.35'
    app() { # SCRIPT: the release's app
        printf '#!/bin/sh\n%s\n' "$1" >"$rel/$tree_name/bin/zookeepr-app"
        tar -czf "$rel/zookeepr-$ver-linux-x86_64.tar.gz" -C "$rel" "$tree_name"
        (cd "$rel" && sha256sum "zookeepr-$ver-linux-x86_64.tar.gz" >SHA256SUMS)
    }
    app 'echo "zookeepr-app: error while loading shared libraries: libxkbcommon-x11.so.0: cannot open shared object file: No such file or directory" >&2; exit 127'
    lacks 'library libxkbcommon-x11.so.0 is missing' 'sudo apt install .*libxkbcommon-x11-0'
    app '[ "$1" = --smoke ] || exit 0; echo "zookeepr-app: smoke FAILED: no GPU" >&2; exit 1'
    zk_display=:0 lacks 'window does not open here yet: no GPU;' 'graphics driver with Vulkan'
    # A display that is none of this computer's, or gone: the app ends without a word of its own.
    app '[ "$1" = --smoke ] || exit 0; echo "thread main panicked at platform.rs:379:" >&2; exit 101'
    zk_display=:55 lacks 'the display :55 cannot be reached'
    ! grep -q 'Vulkan\|apt install' <<<"$out" || bad "it blames the driver for the display: $out"
    app '[ "$1" = --smoke ] || exit 0; echo "zookeepr-app: smoke FAILED: no GPU" >&2; exit 1'
    # Without a display nobody knows, nor where /tmp runs no programs.
    lacks 'start it from your application menu'
    app 'exit 126'
    zk_display=:0 lacks 'start it from your application menu'
    printf '#!/bin/sh\necho "bad CPU" >&2; exit 1\n' >"$rel/$tree_name/bin/zookeepr"
    rm -rf "${home:?}/$share"
    app 'exit 0'
    refused 'does not run on this system: bad CPU'
}

# The list of packages is that of the release notes and of the test on a clean Ubuntu.
case_names_the_runtime_packages() {
    local package
    while read -r package _; do
        [[ -z $package || $package == '#'* ]] || grep -q "^PACKAGES=.*[' ]${package}[ ']" "$installer" || bad "$package is not named"
    done <"$root/ci/runtime-packages.txt"
}

case_update_replaces_all_or_nothing() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name d=$home/$share/zookeepr dir=$home/up out before
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    new_update() { # LABEL [EXTRA-FILE]: a release in $dir, as the app downloads it
        make_release "$rel" "$@"
        rm -rf "$dir"; mkdir "$dir"
        cp "$rel/zookeepr-$ver-linux-x86_64.tar.gz" "$rel/SHA256SUMS" "$rel/install.sh" "$dir/"
    }
    repack() { # after a change in the release's tree
        tar -czf "$dir/zookeepr-$ver-linux-x86_64.tar.gz" -C "$rel" "$tree_name"
        (cd "$dir" && sha256sum "zookeepr-$ver-linux-x86_64.tar.gz" >SHA256SUMS)
    }
    refused() { # WHAT PATTERN
        out=$(run "$dir/install.sh" --update "$dir" 2>&1) && bad "$1 was installed"
        grep -q "$2" <<<"$out" || bad "$1: no reason given: $out"
        [[ $(cd "$home/$share" && find . -type f -print0 | sort -z | xargs -0 sha256sum) == "$before" ]] || bad "$1 changed the install"
    }
    new_update v2
    out=$(run "$dir/install.sh" --update "$dir" 2>&1) || bad "update failed: $out"
    [[ $("$d/bin/zookeepr") == "zookeepr v2" && $("$d/bin/zookeepr-app") == "zookeepr-app v2" ]] || bad "not updated"
    before=$(cd "$home/$share" && find . -type f -print0 | sort -z | xargs -0 sha256sum)
    new_update v3
    tamper "$dir/zookeepr-$ver-linux-x86_64.tar.gz"
    refused "a damaged tarball" SHA256
    local name
    for name in zookeepr-app zookeepr; do
        new_update v3
        printf '#!/bin/sh\necho "libnew.so.9: not found" >&2\nexit 127\n' >"$rel/$tree_name/bin/$name"
        repack
        refused "a $name that does not start here" 'does not run on this system: libnew.so.9'
    done
    # An app that starts but opens no window is no better.
    new_update v3
    printf '#!/bin/sh\n[ "$1" = --smoke ] || exit 0\necho "zookeepr-app: smoke FAILED: no GPU" >&2\necho later >&2\nexit 1\n' \
        >"$rel/$tree_name/bin/zookeepr-app"
    repack
    zk_display=:0 refused "an app without a window" 'the new version cannot open its window on this system: no GPU;'
    # Half of the files cannot be written (the binaries can): none is replaced and no copy is left.
    new_update v3
    chmod 0555 "$home/$share/applications"
    refused "a release that could not be written whole" 'denied'
    chmod 0755 "$home/$share/applications"
    # Whichever rename fails, the manifest's included: every file is the old one again and one new in v3 is gone, also
    # where a file cannot have a second name (no hard links).
    new_update v3 licenses/NEW.txt
    local files
    files=$(($(wc -l <"$d/.install-manifest") + 2))   # and the new file, and the manifest
    printf '#!/bin/sh\ncase $* in *.new.*)\n    echo "$*" >>"%s/mv.log"\n    [ "$(wc -l <"%s/mv.log")" != "$(cat "%s/mv.fail")" ] || { echo "mv: denied" >&2; exit 1; } ;;\nesac\nexec /usr/bin/mv "$@"\n' \
        "$home" "$home" "$home" >"$home/bin-stub/mv"
    chmod +x "$home/bin-stub/mv"
    local n
    for n in $(seq "$files") no-links; do
        if [[ $n == no-links ]]; then
            n=$files
            printf '#!/bin/sh\nexit 1\n' >"$home/bin-stub/ln"
            chmod +x "$home/bin-stub/ln"
        fi
        rm -f "$home/mv.log"
        echo "$n" >"$home/mv.fail"
        refused "an update whose rename $n of $files failed" 'mv: denied'
    done
    [[ $("$d/bin/zookeepr-app") == "zookeepr-app v2" ]] || bad "the old app does not run any more"
    [[ $(tail -n1 "$home/mv.log") == *.install-manifest ]] || bad "the last rename is not the manifest's: $(tail -n1 "$home/mv.log")"
    rm "$home/bin-stub/mv" "$home/bin-stub/ln"
    out=$(run "$dir/install.sh" --update "$dir" 2>&1) || bad "update failed: $out"
    [[ $("$d/bin/zookeepr") == "zookeepr v3" && -f $d/licenses/NEW.txt ]] || bad "not updated after the failures"
    [[ -z $(find "$home/$share" -name '*.new.*' -o -name '*.old.*') ]] || bad "copies left: $(find "$home/$share" -type f)"
    before=$(cd "$home/$share" && find . -type f -print0 | sort -z | xargs -0 sha256sum)
    rm "$dir"/*.tar.gz
    refused "an empty folder" 'holds 0'
    run "$rel/install.sh" --uninstall >/dev/null 2>&1
}

case_purge_and_autostart() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    mkdir -p "$home/.local/state/zookeepr" "$home/.config/zookeepr" "$home/.config/autostart" "$home/$share/zookeepr/core/x"
    echo s >"$home/.local/state/zookeepr/ui.json"; echo c >"$home/.config/zookeepr/config.toml"
    printf '[Desktop Entry]\nX-Zookeepr-Managed=true\n' >"$home/.config/autostart/zookeepr.desktop"
    run "$rel/install.sh" --uninstall >/dev/null 2>&1 || bad "uninstall failed"
    [[ -f $home/.local/state/zookeepr/ui.json && -f $home/.config/zookeepr/config.toml && -d $home/$share/zookeepr/core/x ]] || bad "uninstall removed data"
    [[ ! -e $home/.config/autostart/zookeepr.desktop ]] || bad "managed autostart entry kept"
    printf '[Desktop Entry]\nExec=mine\n' >"$home/.config/autostart/zookeepr.desktop"
    run "$rel/install.sh" >/dev/null 2>&1; run "$rel/install.sh" --uninstall --purge >/dev/null 2>&1 || bad "purge failed"
    [[ ! -e $home/.local/state/zookeepr && ! -e $home/.config/zookeepr && ! -e $home/$share/zookeepr ]] || bad "purge left data"
    [[ -f $home/.config/autostart/zookeepr.desktop ]] || bad "purge removed the user's own autostart file"
    # An empty autostart folder goes only when the app made it.
    local made
    for made in true false; do
        printf 'X-Zookeepr-Managed=true\nX-Zookeepr-Made-Folder=%s\n' "$made" >"$home/.config/autostart/zookeepr.desktop"
        run "$rel/install.sh" >/dev/null 2>&1; run "$rel/install.sh" --uninstall >/dev/null 2>&1 || bad "uninstall failed"
        [[ -d $home/.config/autostart ]] && now=false || now=true
        [[ $now == "$made" ]] || bad "the autostart folder, made by the app: $made, gone: $now"
        mkdir -p "$home/.config/autostart"
    done
}

# AC-SSH-85: a folder that a link or an XDG variable puts elsewhere loses what is zookeepr's and nothing else.
case_purge_spares_your_files() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name out project=$home/projects/zookeepr disk=$home/disk
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    mkdir -p "$disk/state/files/t_1" "$home/.local/state" "$project/core" "$home/.config" "$disk/config"
    ln -s "$disk/state" "$home/.local/state/zookeepr"; ln -s "$disk/config" "$home/.config/zookeepr"
    echo '{}' >"$disk/state/core.json"; echo x >"$disk/state/files/t_1/a"; echo a=1 >"$disk/config/config.toml"
    echo mine >"$disk/state/notes"; echo mine >"$project/core/main.c"; echo '{}' >"$project/core.json"
    out=$(run "$rel/install.sh" --uninstall --purge 2>&1) || bad "purge failed: $out"
    [[ ! -L $home/.local/state/zookeepr && ! -e $disk/state/core.json && ! -e $disk/state/files ]] || bad "purge left the linked state: $out"
    [[ ! -L $home/.config/zookeepr && ! -e $disk/config && ! -e $home/$share/zookeepr ]] || bad "purge left: $out"
    [[ $(cat "$disk/state/notes") == mine ]] || bad "purge took a file from a linked folder"
    run "$rel/install.sh" >/dev/null 2>&1 || bad "reinstall failed"
    out=$(env -i HOME="$home" PATH="$home/bin-stub:/usr/bin:/bin" XDG_STATE_HOME="$home/projects" bash "$rel/install.sh" --uninstall --purge 2>&1) ||
        bad "purge failed: $out"
    [[ -f $project/core/main.c && ! -e $project/core.json ]] || bad "purge took a project called zookeepr"
    grep -q 'holds others' <<<"$out" || bad "it does not say what stays: $out"
    # The core's copies are in ~/.local/share wherever XDG_DATA_HOME leads, and its socket is in the runtime dir.
    local elsewhere=(env -i HOME="$home" PATH="$home/bin-stub:/usr/bin:/bin" XDG_DATA_HOME="$home/data" XDG_RUNTIME_DIR="$home/rt" bash "$rel/install.sh")
    core_there() { mkdir -p "$home/$share/zookeepr/core/0.1.0-01234567" "$home/rt/zookeepr"; : >"$home/rt/zookeepr/core.sock"; : >"$home/rt/zookeepr/mine"; }
    "${elsewhere[@]}" >/dev/null 2>&1 || bad "install with XDG_DATA_HOME failed"
    core_there
    out=$("${elsewhere[@]}" --uninstall --purge 2>&1) || bad "purge failed: $out"
    [[ ! -e $home/$share/zookeepr && ! -e $home/data/zookeepr && ! -e $home/rt/zookeepr/core.sock ]] || bad "purge left the core's copies or socket: $out"
    [[ -e $home/rt/zookeepr/mine ]] || bad "purge took a file from the runtime dir"
    # Another installation there is not this one's.
    run "$rel/install.sh" >/dev/null 2>&1 || bad "reinstall failed"
    "${elsewhere[@]}" >/dev/null 2>&1 || bad "install with XDG_DATA_HOME failed"
    core_there
    "${elsewhere[@]}" --uninstall --purge >/dev/null 2>&1 || bad "purge failed"
    [[ -x $home/$share/zookeepr/bin/zookeepr && -d $home/$share/zookeepr/core/0.1.0-01234567 ]] || bad "purge took another installation"
    # A manifest that somebody changed names no file of yours.
    run "$rel/install.sh" >/dev/null 2>&1 || bad "reinstall failed"
    mkdir -p "$home/$share/other"; echo mine >"$home/$share/other/data"
    echo other/data >>"$home/$share/zookeepr/.install-manifest"
    run "$rel/install.sh" --uninstall >/dev/null 2>&1 || bad "uninstall failed"
    [[ -f $home/$share/other/data ]] || bad "uninstall followed a manifest line that is not zookeepr's"
}

# A core that logs its calls, and the instance variables it was called with, to $home/stop.log.
stub_core() {
    printf '#!/bin/sh\n{ echo "$*"; env | grep ^ZOOKEEPR_ | grep -v ^ZOOKEEPR_RELEASE_URL= | sort; } >>"%s/stop.log"\n' "$home" >"$home/$share/zookeepr/bin/zookeepr"
}
stopped_and_unhooked=$'core stop --no-resume\nagent hooks remove'

# With and without --purge, the uninstall stops this install's core and removes its session hooks, as on Windows.
case_uninstall_stops_the_core_and_removes_the_hooks() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name purge
    for purge in '' --purge; do
        rm -f "$home/stop.log"
        run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
        stub_core
        # shellcheck disable=SC2086
        run "$rel/install.sh" --uninstall $purge >/dev/null 2>&1 || bad "uninstall $purge failed"
        [[ $(cat "$home/stop.log" 2>/dev/null) == "$stopped_and_unhooked" ]] ||
            bad "uninstall $purge: $(cat "$home/stop.log" 2>/dev/null)"
        [[ ! -e $home/$share/zookeepr/bin ]] || bad "uninstall $purge left the binaries"
    done
    # A program from before `core stop --no-resume` refuses the flag (exit 2) and is asked without it.
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    rm -f "$home/stop.log"
    printf '#!/bin/sh\necho "$*" >>"%s/stop.log"\n[ "$3" != --no-resume ] || exit 2\n' "$home" >"$home/$share/zookeepr/bin/zookeepr"
    run "$rel/install.sh" --uninstall >/dev/null 2>&1 || bad "uninstall of an older program failed"
    [[ $(cat "$home/stop.log" 2>/dev/null) == $'core stop --no-resume\ncore stop\nagent hooks remove' ]] ||
        bad "an older program: $(cat "$home/stop.log" 2>/dev/null)"
    # A core that `core stop` did not reach still holds core.lock: nothing is removed under it.
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    stub_core
    local lock=$home/.local/state/zookeepr/core.lock holder _ said
    mkdir -p "${lock%/*}"; echo kept >"${lock%/*}/workspace.json"
    ( exec 9>>"$lock"; flock 9; exec sleep 30 ) &
    holder=$!
    for _ in $(seq 100); do flock -n "$lock" true 2>/dev/null || break; sleep 0.05; done
    for purge in '' --purge; do
        # shellcheck disable=SC2086
        said=$(run "$rel/install.sh" --uninstall $purge 2>&1) && bad "uninstall $purge under a running core went on"
        grep -q 'core still runs' <<<"$said" || bad "uninstall $purge does not say a core runs: $said"
        [[ -e $home/$share/zookeepr/bin/zookeepr && -L $home/.local/bin/zookeepr && -e ${lock%/*}/workspace.json ]] ||
            bad "uninstall $purge removed something under a running core"
    done
    kill "$holder" 2>/dev/null || true
    wait "$holder" 2>/dev/null || true
    said=$(run "$rel/install.sh" --uninstall 2>&1) || bad "uninstall after the core ended failed: $said"
    # A config that could not be changed is reported, and the uninstall still finishes.
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    printf '#!/bin/sh\nexit 1\n' >"$home/$share/zookeepr/bin/zookeepr"
    local out
    out=$(run "$rel/install.sh" --uninstall 2>&1) || bad "uninstall with a failing hooks removal failed"
    grep -q 'session hooks may be left behind' <<<"$out" || bad "no warning about the hooks: $out"
    grep -q 'core stop failed' <<<"$out" || bad "no warning about the core: $out"
    [[ ! -e $home/$share/zookeepr/bin ]] || bad "a failing hooks removal stopped the uninstall"
    # No core to stop is no failure.
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    printf '#!/bin/sh\n[ "$1" = core ] || exit 0\necho "no core is running (refused)"\nexit 3\n' >"$home/$share/zookeepr/bin/zookeepr"
    out=$(run "$rel/install.sh" --uninstall 2>&1) || bad "uninstall with no core failed"
    grep -q 'core stop failed' <<<"$out" && bad "no core is reported as a failure: $out"
    grep -q 'bring terminals back' <<<"$out" && bad "a hint about terminals nobody gave: $out"
    # That it could not stop the records either is passed on (AC-RESUME-07).
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    printf '#!/bin/sh\n[ "$1" = core ] || exit 0\necho "no core is running (refused)"\necho "zookeepr core stop: the next start may bring terminals back: too new" >&2\nexit 3\n' >"$home/$share/zookeepr/bin/zookeepr"
    out=$(run "$rel/install.sh" --uninstall 2>&1) || bad "uninstall with records it cannot stop failed"
    grep -q 'the next start may bring terminals back: too new' <<<"$out" || bad "no hint about the terminals: $out"
    grep -q 'core stop failed' <<<"$out" && bad "no core is reported as a failure: $out"
    true
}

# The app starts a core again as soon as it loses one, which puts the hooks back: the uninstall is refused while it
# runs, and --force quits it first.
case_uninstall_with_the_app_running() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name dest=$home/$share/zookeepr out app fifo=$home/app.fifo purge
    mkfifo "$fifo"
    start_app() { # runs the installed "app": a copy of bash that waits, so its executable is the installed one
        cp "$(command -v bash)" "$dest/bin/zookeepr-app"
        "$dest/bin/zookeepr-app" -c 'read -r -t 30 <>"$0"' "$fifo" &
        app=$!
        local _
        for _ in $(seq 100); do [[ /proc/$app/exe -ef $dest/bin/zookeepr-app ]] && return; sleep 0.05; done
        bad "the app did not start"
    }
    refused_for_app() { # WHAT args…
        local what=$1; shift
        out=$(run "$rel/install.sh" "$@" 2>&1) && bad "$what was not refused"
        grep -q 'quit it from its tray icon' <<<"$out" || bad "$what: the refusal does not say to quit: $out"
        [[ -e $dest/bin/zookeepr-app && ! -e $home/stop.log ]] || bad "$what changed something"
    }
    for purge in '' --purge; do
        rm -f "$home/stop.log"
        run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
        stub_core
        start_app
        # shellcheck disable=SC2086
        refused_for_app "uninstall $purge with the app running" --uninstall $purge
        # An upgrade replaced its executable since it started.
        cp "$(command -v bash)" "$dest/bin/new" && mv -f "$dest/bin/new" "$dest/bin/zookeepr-app"
        # shellcheck disable=SC2086
        refused_for_app "uninstall $purge with a replaced app running" --uninstall $purge
        # shellcheck disable=SC2086
        out=$(run "$rel/install.sh" --uninstall $purge --force 2>&1) || bad "uninstall $purge --force failed: $out"
        kill -0 "$app" 2>/dev/null && { bad "uninstall $purge --force left the app running"; kill "$app"; }
        wait "$app" 2>/dev/null || true
        [[ $(cat "$home/stop.log" 2>/dev/null) == "$stopped_and_unhooked" ]] ||
            bad "uninstall $purge --force: $(cat "$home/stop.log" 2>/dev/null)"
        [[ ! -e $dest/bin ]] || bad "uninstall $purge --force left the binaries"
    done
    # Installing again replaces the program under the app that runs, and says what that app has to do.
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    start_app
    out=$(run "$rel/install.sh" 2>&1) || bad "installing again with the app running failed: $out"
    grep -q 'zookeepr is running: quit and start it again to use the new version' <<<"$out" ||
        bad "installing again says nothing of the running app: $out"
    kill "$app"; wait "$app" 2>/dev/null || true
    out=$(run "$rel/install.sh" 2>&1) || bad "installing again failed: $out"
    grep -q 'is running' <<<"$out" && bad "installing again takes the app for running: $out"
    # Another build's app using this install's state dir holds its app.lock: it cannot be quit from here.
    rm -f "$home/stop.log"
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    stub_core
    local lock=$home/.local/state/zookeepr/app.lock holder _
    mkdir -p "${lock%/*}"
    ( exec 9>>"$lock"; flock 9; exec sleep 30 ) &
    holder=$!
    for _ in $(seq 100); do flock -n "$lock" true 2>/dev/null || break; sleep 0.05; done
    refused_for_app "uninstall with app.lock held" --uninstall
    out=$(run "$rel/install.sh" --uninstall --force 2>&1) && bad "uninstall --force with app.lock still held went on"
    [[ -e $dest/bin/zookeepr && ! -e $home/stop.log ]] || bad "uninstall --force with app.lock held changed something"
    kill "$holder" 2>/dev/null || true
    wait "$holder" 2>/dev/null || true
    out=$(run "$rel/install.sh" --uninstall 2>&1) || bad "uninstall after the app quit failed: $out"
}

# Dogfooding (DECISIONS, Agent decisions 2026-12-20): uninstalling inside a terminal of this install would end that
# terminal with the core, so it needs --force there; its `core stop` always targets this install, never the terminal's
# own core.
case_uninstall_inside_its_own_terminal() {
    new_home; make_release "$work/rel-$case_name"
    local rel=$work/rel-$case_name dest out
    dest=$home/$share/zookeepr
    # Another instance (a dev build's): its home, which its terminals name in their variables.
    local dev=$home/dev/.dev-home dev_vars
    mkdir -p "$dev/state" "$dev/config"
    echo kept >"$dev/state/workspace.json"; echo kept >"$dev/config/config.toml"
    dev_vars=(ZOOKEEPR_HOME="$dev" ZOOKEEPR_STATE_DIR="$dev/state")
    dev_kept() { [[ $(cat "$dev/state/workspace.json" "$dev/config/config.toml" 2>/dev/null) == $'kept\nkept' ]] || bad "$1 touched the other instance"; }
    local xdg=()   # extra variables of one in_terminal call
    in_terminal() { # BIN_DIR args…: install.sh in a zookeepr terminal whose core runs from BIN_DIR
        local bin=$1; shift
        env -i HOME="$home" PATH="$home/bin-stub:/usr/bin:/bin" TMPDIR="$work" ZOOKEEPR_TERMINAL_ID=t_1 ZOOKEEPR_ENV=native \
            ZOOKEEPR_SOCKET="$home/hosting.sock" ZOOKEEPR_BIN_DIR="$bin" "${dev_vars[@]}" "${xdg[@]}" bash "$rel/install.sh" "$@"
    }
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "install failed"; return; }
    local terminal_bin=$home/.local/state/zookeepr/terminal-bin versioned=$dest/core/0.0.1-abcd1234
    mkdir -p "$terminal_bin" "$versioned"
    ln -s "$home/.local/state" "$home/state-link"
    ln -s "$home/$share" "$home/share-link"
    stub_core
    refused() { # WHAT BIN_DIR args…
        local what=$1; shift
        out=$(in_terminal "$@" 2>&1) && bad "$what was not refused"
        grep -q -- "--force" <<<"$out" || bad "$what: the refusal does not name --force: $out"
    }
    local purge
    for purge in '' --purge; do
        # shellcheck disable=SC2086
        {
            refused "uninstall $purge in a terminal of an older core" "$versioned" --uninstall $purge
            refused "uninstall $purge in its own terminal" "$terminal_bin" --uninstall $purge
            xdg=(XDG_STATE_HOME="$home/.local/state/" XDG_DATA_HOME="$home/$share/")
            refused "uninstall $purge with trailing slashes" "$terminal_bin" --uninstall $purge
            refused "uninstall $purge with trailing slashes, older core" "$versioned" --uninstall $purge
            xdg=(XDG_STATE_HOME="$home/state-link" XDG_DATA_HOME="$home/share-link")
            refused "uninstall $purge through a link" "$terminal_bin" --uninstall $purge
            refused "uninstall $purge through a link, older core" "$versioned" --uninstall $purge
            xdg=()
        }
    done
    # With a state dir of its own, a terminal of this install still names the socket `core stop` reaches: in the runtime
    # dir, or without one in the default state dir.
    local socket
    mkdir -p "$home/rt/zookeepr" "$home/.local/state/zookeepr/run" "$home/custom/terminal-bin"
    : >"$home/rt/zookeepr/core.sock"; : >"$home/.local/state/zookeepr/run/core.sock"
    ln -s "$home/rt" "$home/rt-link"
    for socket in rt/zookeepr/core.sock rt-link/zookeepr/core.sock .local/state/zookeepr/run/core.sock; do
        xdg=(XDG_RUNTIME_DIR="$home/rt" ZOOKEEPR_STATE_DIR="$home/custom" ZOOKEEPR_SOCKET="$home/$socket")
        refused "uninstall in a terminal of $socket with a state dir of its own" "$home/custom/terminal-bin" --uninstall
    done
    xdg=()
    rm -rf "$home/rt" "$home/rt-link" "$home/custom" "$home/.local/state/zookeepr/run"
    [[ -x $dest/bin/zookeepr && -d $terminal_bin && ! -e $home/stop.log ]] || bad "a refused uninstall changed something"
    # With --force, in a real terminal (a python pty.fork holds the pty, as the PTY holder does): the stub core stop hangs that
    # terminal up as stopping the real core does, by ending its holder (SIGKILL, so the pty closes); the purge, detached
    # first, still finishes.
    stub_core
    printf '[ "$1" = core ] || exit 0\nfor i in $(seq 100); do [ -s "%s/pty.pid" ] && break; sleep 0.05; done\nkill -KILL "$(cat "%s/pty.pid")" 2>/dev/null\n' \
        "$home" "$home" >>"$dest/bin/zookeepr"
    local holder='import os, pty, sys
pid, fd = pty.fork()
if pid == 0:
    os.execvp(sys.argv[1], sys.argv[1:])
while True:
    try:
        b = os.read(fd, 4096)
    except OSError:
        break
    if not b:
        break
    os.write(1, b)
os.waitpid(pid, 0)'
    python3 -c "$holder" env -i HOME="$home" PATH="$home/bin-stub:/usr/bin:/bin" TMPDIR="$work" ZOOKEEPR_TERMINAL_ID=t_1 \
        ZOOKEEPR_ENV=native ZOOKEEPR_SOCKET="$home/hosting.sock" ZOOKEEPR_BIN_DIR="$dest/core/0.0.1-abcd1234" "${dev_vars[@]}" \
        bash "$rel/install.sh" --uninstall --purge --force </dev/null >"$home/pty.out" 2>&1 &
    echo $! >"$home/pty.pid"
    purged() { local _; for _ in $(seq 100); do [[ -e $dest ]] || return 0; sleep 0.05; done; return 1; }
    purged || bad "purge --force in its own terminal left $dest: $(cat "$home/pty.out")"
    wait "$(cat "$home/pty.pid")" || true
    [[ ! -e $home/.local/state/zookeepr ]] || bad "purge --force left the state"
    [[ $(cat "$home/stop.log" 2>/dev/null) == "$stopped_and_unhooked" ]] || bad "core stop ran with the terminal's variables: $(cat "$home/stop.log" 2>/dev/null)"
    grep -q 'uninstall finishes on its own (log: ' "$home/pty.out" || bad "no word of the detached uninstall: $(cat "$home/pty.out")"
    # Where systemd runs the cores, the detached purge is a unit of its own (out of the holder's control group).
    rm -f "$home/stop.log" "$home/pty.pid"
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "reinstall failed"; return; }
    mkdir -p "$home/.local/state/zookeepr" "$dest/core/0.0.1-abcd1234" "$home/rt/systemd"
    : >"$home/rt/systemd/private"
    stub_core
    printf '#!/bin/bash\nopts=()\nwhile [[ $1 == --* ]]; do opts+=("$1"); shift; done\necho "${opts[*]}" >>"%s/systemd-run.log"\nsetsid "$@" </dev/null >/dev/null 2>&1 &\n' \
        "$home" >"$home/bin-stub/systemd-run"
    chmod +x "$home/bin-stub/systemd-run"
    env -i HOME="$home" PATH="$home/bin-stub:/usr/bin:/bin" TMPDIR="$work" XDG_RUNTIME_DIR="$home/rt" ZOOKEEPR_TERMINAL_ID=t_1 \
        ZOOKEEPR_SOCKET="$home/hosting.sock" ZOOKEEPR_BIN_DIR="$dest/core/0.0.1-abcd1234" "${dev_vars[@]}" \
        bash "$rel/install.sh" --uninstall --purge --force >/dev/null 2>&1 || bad "purge --force under systemd failed"
    purged || bad "purge --force under systemd left $dest"
    [[ $(cat "$home/systemd-run.log" 2>/dev/null) == "--user --collect --quiet --setenv=HOME=$home --setenv=PATH=$home/bin-stub:/usr/bin:/bin --setenv=XDG_RUNTIME_DIR=$home/rt" ]] ||
        bad "systemd-run: $(cat "$home/systemd-run.log" 2>/dev/null)"
    [[ $(cat "$home/stop.log" 2>/dev/null) == "$stopped_and_unhooked" ]] || bad "core stop under systemd: $(cat "$home/stop.log" 2>/dev/null)"
    rm -rf "$home/rt" "$home/bin-stub/systemd-run"
    # A plain uninstall with --force detaches too, and keeps the data; nothing goes while a core still runs.
    rm -f "$home/stop.log"
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "reinstall failed"; return; }
    mkdir -p "$terminal_bin" "$versioned"
    stub_core
    local lock=$home/.local/state/zookeepr/core.lock core log _
    ( exec 9>>"$lock"; flock 9; exec sleep 30 ) &
    core=$!
    for _ in $(seq 100); do flock -n "$lock" true 2>/dev/null || break; sleep 0.05; done
    out=$(in_terminal "$versioned" --uninstall --force 2>&1) || bad "uninstall --force under a running core did not detach: $out"
    log=$(sed -n 's/.*(log: \(.*\)).*/\1/p' <<<"$out")
    for _ in $(seq 100); do grep -q 'core still runs' "$log" 2>/dev/null && break; sleep 0.05; done
    grep -q 'core still runs' "$log" || bad "the detached uninstall does not say a core runs: $(cat "$log")"
    kill "$core" 2>/dev/null || true
    wait "$core" 2>/dev/null || true
    [[ -e $dest/bin/zookeepr && -L $home/.local/bin/zookeepr ]] || bad "the detached uninstall removed something under a running core"
    rm -f "$home/stop.log"
    out=$(in_terminal "$versioned" --uninstall --force 2>&1) || bad "uninstall --force in its own terminal failed: $out"
    grep -q 'uninstall finishes on its own' <<<"$out" || bad "uninstall --force did not detach: $out"
    # It is over with its last word: until then it takes the files of its manifest, also those a new install would put there.
    log=$(sed -n 's/.*(log: \(.*\)).*/\1/p' <<<"$out")
    for _ in $(seq 100); do grep -q 'uninstalled; ' "$log" 2>/dev/null && break; sleep 0.05; done
    [[ ! -e $dest/bin ]] || bad "uninstall --force left the binaries: $(cat "$log")"
    [[ ! -L $home/.local/bin/zookeepr ]] || bad "uninstall --force left the links"
    [[ $(cat "$home/stop.log" 2>/dev/null) == "$stopped_and_unhooked" ]] || bad "detached plain uninstall: $(cat "$home/stop.log" 2>/dev/null)"
    [[ -d $terminal_bin && -d $versioned ]] || bad "a plain uninstall removed data"
    # A terminal of another instance (a dev build's) is not ended: no --force needed, and its core is left alone.
    rm -f "$home/stop.log"
    run "$rel/install.sh" >/dev/null 2>&1 || { bad "reinstall failed"; return; }
    stub_core
    mkdir -p "$home/dev/.dev-home/state/terminal-bin"
    in_terminal "$home/dev/.dev-home/state/terminal-bin" --uninstall --purge >/dev/null 2>&1 || bad "purge from another instance's terminal failed"
    [[ $(cat "$home/stop.log" 2>/dev/null) == "$stopped_and_unhooked" ]] || bad "core stop reached the terminal's core: $(cat "$home/stop.log" 2>/dev/null)"
    [[ ! -e $dest && ! -e $home/.local/state/zookeepr ]] || bad "purge from another instance's terminal left this install"
    dev_kept "uninstall and purge"
    run "$rel/install.sh" --force >/dev/null 2>&1 && bad "--force without --uninstall was accepted"
}

cases=("$@")
((${#cases[@]})) || mapfile -t cases < <(declare -F | sed -n 's/^declare -f case_//p')
for c in "${cases[@]}"; do
    case_name=$c
    echo "install_sh: $c"
    "case_$c" || true   # a case ends on `run … && bad` lists; its checks are the verdict
done
((fail == 0)) && echo "install_sh: ok (${#cases[@]} cases)"
exit "$fail"
