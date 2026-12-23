#!/usr/bin/env bash
# Download and unpack the pinned third-party artifacts into third_party/ (PLAN §libghostty-vt binding and build).
# Pins come from the justfile (`set export`): GHOSTTY_VT_*, CONPTY_*. Every download is verified against its
# SHA-256 before it is used. A wrong hash fails the run and never gets "repaired" by a silent re-download.
set -euo pipefail
cd "$(dirname "$0")/.."

: "${GHOSTTY_VT_VERSION:?run through just (the pins live in the justfile)}"
: "${GHOSTTY_VT_URL_BASE:?}" "${GHOSTTY_VT_SRC_SHA256:?}" "${GHOSTTY_VT_DEPS_SHA256:?}" "${GHOSTTY_VT_WIN_SHA256:?}"
: "${CONPTY_VERSION:?}" "${CONPTY_URL:?}" "${CONPTY_NUPKG_SHA256:?}" "${CONPTY_DLL_SHA256:?}" "${CONPTY_OPENCONSOLE_SHA256:?}"

tp=third_party
stamps=$tp/.stamps
mkdir -p "$tp" "$stamps"

die() { echo "fetch: $*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "missing tool: $1"; }
need curl; need sha256sum; need tar; need unzip

sha_of() { sha256sum "$1" | cut -d' ' -f1; }

# verify FILE SHA: returns 1, naming both hashes, when they differ.
verify() {
    local got
    got=$(sha_of "$1")
    if [[ $got != "$2" ]]; then
        echo "fetch: $1: sha256 $got, expected $2" >&2
        return 1
    fi
}

# download NAME URL SHA: no-op when the file is present and correct; a present file with a wrong hash is an error.
download() {
    local name=$1 url=$2 sha=$3 dest=$tp/$1
    if [[ -f $dest ]]; then
        local got
        got=$(sha_of "$dest")
        [[ $got == "$sha" ]] || die "$dest: sha256 $got, expected $sha (corrupt or replaced file: delete it and run \`just fetch\` again)"
        echo "ok   $name"
        return
    fi
    echo "get  $name"
    rm -f "$dest.part"
    curl --fail --location --silent --show-error --retry 3 --output "$dest.part" "$url"
    verify "$dest.part" "$sha" || { rm -f "$dest.part"; exit 1; }
    mv "$dest.part" "$dest"
}

# unpack_stamped NAME SHA CHECK_PATH CMD...: run CMD (which creates $tp/<dir>) unless the stamp for this exact
# archive hash is current and CHECK_PATH exists.
unpack_stamped() {
    local name=$1 sha=$2 check=$3
    shift 3
    if [[ -e $tp/$check && -f $stamps/$name && $(<"$stamps/$name") == "$sha" ]]; then
        return
    fi
    "$@"
    [[ -e $tp/$check ]] || die "$name: expected $tp/$check after unpacking"
    printf '%s' "$sha" >"$stamps/$name"
}

v=$GHOSTTY_VT_VERSION
src=libghostty-vt-$v.tar.gz
deps=libghostty-vt-$v-deps.tar.gz
win=ghostty-vt-$v-x86_64-windows-gnu.zip
nupkg=Microsoft.Windows.Console.ConPTY.$CONPTY_VERSION.nupkg

download "$src" "$GHOSTTY_VT_URL_BASE/$src" "$GHOSTTY_VT_SRC_SHA256"
download "$deps" "$GHOSTTY_VT_URL_BASE/$deps" "$GHOSTTY_VT_DEPS_SHA256"
download "$win" "$GHOSTTY_VT_URL_BASE/$win" "$GHOSTTY_VT_WIN_SHA256"
download "$nupkg" "$CONPTY_URL" "$CONPTY_NUPKG_SHA256"

# The source and deps tarballs unpack side by side; `zig build --system third_party/libghostty-vt-<v>-deps` then
# needs no network (PACKAGING-LIBGHOSTTY.md).
unpack_clean() { rm -rf "$tp/$1"; tar -xzf "$tp/$2" -C "$tp"; }
unpack_stamped "$src" "$GHOSTTY_VT_SRC_SHA256" "libghostty-vt-$v/LIB_VERSION" unpack_clean "libghostty-vt-$v" "$src"
unpack_stamped "$deps" "$GHOSTTY_VT_DEPS_SHA256" "libghostty-vt-$v-deps" unpack_clean "libghostty-vt-$v-deps" "$deps"

# Windows prebuilt: bin/ghostty-vt.dll (+ .pdb), lib/ghostty-vt.lib (import lib), include/.
unpack_win() { rm -rf "$tp/ghostty-vt-$v-x86_64-windows-gnu"; unzip -q -o "$tp/$win" -d "$tp"; }
unpack_stamped "$win" "$GHOSTTY_VT_WIN_SHA256" "ghostty-vt-$v-x86_64-windows-gnu/bin/ghostty-vt.dll" unpack_win

# ConPTY: third_party/conpty/conpty.dll and third_party/conpty/x64/OpenConsole.exe, the layout shipped beside
# zookeepr.exe. The two files are hash-pinned individually as well.
unpack_conpty() {
    local work
    work=$(mktemp -d)
    unzip -q -o "$tp/$nupkg" -d "$work"
    verify "$work/runtimes/win-x64/native/conpty.dll" "$CONPTY_DLL_SHA256" || { rm -rf "$work"; exit 1; }
    verify "$work/build/native/runtimes/x64/OpenConsole.exe" "$CONPTY_OPENCONSOLE_SHA256" || { rm -rf "$work"; exit 1; }
    rm -rf "$tp/conpty"
    mkdir -p "$tp/conpty/x64"
    cp "$work/runtimes/win-x64/native/conpty.dll" "$tp/conpty/conpty.dll"
    cp "$work/build/native/runtimes/x64/OpenConsole.exe" "$tp/conpty/x64/OpenConsole.exe"
    rm -rf "$work"
}
# Every version unpacks into the same folder, so only the files themselves say which one is there: after a switch of
# branches they may be another pin's.
conpty_current() {
    [[ -f $tp/conpty/conpty.dll && -f $tp/conpty/x64/OpenConsole.exe &&
        $(sha_of "$tp/conpty/conpty.dll") == "$CONPTY_DLL_SHA256" &&
        $(sha_of "$tp/conpty/x64/OpenConsole.exe") == "$CONPTY_OPENCONSOLE_SHA256" ]]
}
conpty_current || unpack_conpty

echo "fetch: third_party/ is up to date (libghostty-vt $v, ConPTY $CONPTY_VERSION)"
