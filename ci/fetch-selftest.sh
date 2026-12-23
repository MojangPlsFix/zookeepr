#!/usr/bin/env bash
# `just fetch-selftest` (ROADMAP M0.B4; AC-BUILD-04, AC-PTY-03): the artifacts `just fetch` left in third_party/ match
# the justfile pins, and a copy of ci/fetch.sh, run in sandboxes under a temp dir against a local file:// mirror,
#   - works from a filled cache with no download at all (and again once every stamp is current);
#   - replaces the ConPTY files another branch's pin left in the shared folder;
#   - downloads all four artifacts from a correct mirror;
#   - refuses an artifact with one byte flipped in the mirror or in the cache, and an altered pin (one hex digit),
#     leaving nothing at the artifact's final path (no ConPTY files for the nupkg and the two ConPTY file pins).
# A `curl` shim on PATH logs every call and refuses non-file:// URLs, so the selftest never touches the network.
set -euo pipefail
cd "$(dirname "$0")/.."

: "${GHOSTTY_VT_VERSION:?run through just (the pins live in the justfile)}"
: "${GHOSTTY_VT_SRC_SHA256:?}" "${GHOSTTY_VT_DEPS_SHA256:?}" "${GHOSTTY_VT_WIN_SHA256:?}"
: "${CONPTY_VERSION:?}" "${CONPTY_NUPKG_SHA256:?}" "${CONPTY_DLL_SHA256:?}" "${CONPTY_OPENCONSOLE_SHA256:?}"

v=$GHOSTTY_VT_VERSION
# artifact file name -> the justfile variable pinning it, in ci/fetch.sh's download order.
names=("libghostty-vt-$v.tar.gz" "libghostty-vt-$v-deps.tar.gz" "ghostty-vt-$v-x86_64-windows-gnu.zip"
    "Microsoft.Windows.Console.ConPTY.$CONPTY_VERSION.nupkg")
pins=(GHOSTTY_VT_SRC_SHA256 GHOSTTY_VT_DEPS_SHA256 GHOSTTY_VT_WIN_SHA256 CONPTY_NUPKG_SHA256)
nupkg=${names[3]}

fail() { echo "fetch-selftest: FAIL $*" >&2; exit 1; }
sha_of() { sha256sum "$1" | cut -d' ' -f1; }
# One hex digit changed.
alter() { if [[ ${1:0:1} == 0 ]]; then echo "1${1:1}"; else echo "0${1:1}"; fi; }
# Flip the low bit of the byte in the middle of the file, in place.
flip() {
    local off byte
    off=$(($(stat -c %s "$1") / 2))
    byte=$(od -An -tu1 -j "$off" -N1 "$1" | tr -d ' ')
    printf "\\$(printf %03o $((byte ^ 1)))" | dd of="$1" bs=1 seek="$off" conv=notrunc status=none
}

# 1. The cached artifacts are the pinned ones.
for i in "${!names[@]}"; do
    f=third_party/${names[i]}
    [[ -f $f ]] || fail "$f is missing: run \`just fetch\` first"
    [[ $(sha_of "$f") == "${!pins[i]}" ]] || fail "$f: sha256 $(sha_of "$f"), expected ${pins[i]}=${!pins[i]}"
done
echo "ok   cached artifacts match the justfile pins"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mirror=$work/mirror
mkdir -p "$mirror" "$work/bin"
for n in "${names[@]}"; do cp "third_party/$n" "$mirror/$n"; done
cat >"$work/bin/curl" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$work/curl.log"
for a; do case \$a in http://*|https://*) echo "curl shim: network URL \$a refused" >&2; exit 7 ;; esac; done
exec $(command -v curl) "\$@"
EOF
chmod +x "$work/bin/curl"

case_n=0
# sandbox [SEED]: a fresh root with a copy of ci/fetch.sh; SEED=cache fills third_party/ with the cached artifacts.
sandbox() {
    local m
    root=$work/case$((++case_n))
    mkdir -p "$root/ci" "$root/third_party"
    cp ci/fetch.sh "$root/ci/fetch.sh"
    if [[ ${1:-} == cache ]]; then
        for m in "${names[@]}"; do cp "$mirror/$m" "$root/third_party/$m"; done
    fi
    : >"$work/curl.log"
}
# run_fetch MIRROR [VAR=VALUE...]: ci/fetch.sh in $root with downloads from MIRROR; sets $rc, output in $root.log.
run_fetch() {
    local from=$1
    shift
    rc=0
    env PATH="$work/bin:$PATH" GHOSTTY_VT_URL_BASE="file://$from" CONPTY_URL="file://$from/$nupkg" "$@" \
        bash "$root/ci/fetch.sh" >"$root.log" 2>&1 || rc=$?
}
expect_fail() { # case-name grep-pattern
    ((rc != 0)) || { cat "$root.log" >&2; fail "$1: ci/fetch.sh exited 0"; }
    grep -q -- "$2" "$root.log" || { cat "$root.log" >&2; fail "$1: no \`$2\` in the output"; }
}
expect_absent() { # case-name path...
    local c=$1 p
    shift
    for p; do [[ ! -e $root/third_party/$p ]] || fail "$c: third_party/$p exists"; done
}
downloads() { grep -c . "$work/curl.log" || true; }

# 2. Cached: no download at all, everything unpacked; a second run with current stamps is a no-op.
sandbox cache
run_fetch "$work/offline"
((rc == 0)) || { cat "$root.log" >&2; fail "cached: ci/fetch.sh exited $rc"; }
(($(downloads) == 0)) || fail "cached: ci/fetch.sh called curl: $(cat "$work/curl.log")"
for p in "libghostty-vt-$v/LIB_VERSION" "libghostty-vt-$v-deps" "ghostty-vt-$v-x86_64-windows-gnu/bin/ghostty-vt.dll" \
    conpty/conpty.dll conpty/x64/OpenConsole.exe; do
    [[ -e $root/third_party/$p ]] || fail "cached: third_party/$p was not unpacked"
done
[[ $(sha_of "$root/third_party/conpty/conpty.dll") == "$CONPTY_DLL_SHA256" ]] || fail "cached: conpty.dll hash"
run_fetch "$work/offline"
((rc == 0 && $(downloads) == 0)) || { cat "$root.log" >&2; fail "cached rerun: exit $rc, $(downloads) downloads"; }
echo "ok   cached third_party/ needs no network (first run and rerun)"

# Another branch's `just fetch` left the files of its pin in the shared folder; this pin's stamps are from before that.
for p in conpty/conpty.dll conpty/x64/OpenConsole.exe; do
    flip "$root/third_party/$p"
    run_fetch "$work/offline"
    ((rc == 0 && $(downloads) == 0)) || { cat "$root.log" >&2; fail "other pin's $p: exit $rc, $(downloads) downloads"; }
    [[ $(sha_of "$root/third_party/conpty/conpty.dll") == "$CONPTY_DLL_SHA256" &&
        $(sha_of "$root/third_party/conpty/x64/OpenConsole.exe") == "$CONPTY_OPENCONSOLE_SHA256" ]] ||
        fail "other pin's $p was kept"
done
echo "ok   the ConPTY files of another pin are replaced"

# 3. A correct mirror: every artifact is downloaded and verified (so the refusals below are the hash checks).
sandbox
run_fetch "$mirror"
((rc == 0)) || { cat "$root.log" >&2; fail "mirror: ci/fetch.sh exited $rc"; }
(($(downloads) == ${#names[@]})) || fail "mirror: expected ${#names[@]} downloads, got $(downloads)"
for i in "${!names[@]}"; do
    [[ $(sha_of "$root/third_party/${names[i]}") == "${!pins[i]}" ]] || fail "mirror: ${names[i]} hash"
done
echo "ok   a correct mirror downloads all ${#names[@]} artifacts"

for i in "${!names[@]}"; do
    n=${names[i]}
    extra=()
    [[ $n == "$nupkg" ]] && extra=(conpty)

    # 4. One byte flipped in the mirror: refused, nothing at the final path, no partial file left.
    bad=$work/mirror-bad-$i
    mkdir -p "$bad"
    for m in "${names[@]}"; do ln "$mirror/$m" "$bad/$m"; done
    rm "$bad/$n" && cp "$mirror/$n" "$bad/$n" && flip "$bad/$n"
    sandbox
    run_fetch "$bad"
    expect_fail "tampered download $n" "expected ${!pins[i]}"
    expect_absent "tampered download $n" "$n" "$n.part" "${extra[@]}"
    rm -rf "$bad"

    # 5. One byte flipped in the cache: refused without a silent re-download; the bad file stays as it was.
    sandbox cache
    flip "$root/third_party/$n"
    before=$(sha_of "$root/third_party/$n")
    run_fetch "$mirror"
    expect_fail "tampered cache $n" "corrupt or replaced file"
    (($(downloads) == 0)) || fail "tampered cache $n: ci/fetch.sh re-downloaded"
    [[ $(sha_of "$root/third_party/$n") == "$before" ]] || fail "tampered cache $n: the file was replaced"
    expect_absent "tampered cache $n" "${extra[@]}"

    # 6. The pin altered by one hex digit (AC-PTY-03 for the nupkg): refused, nothing at the final path.
    sandbox
    run_fetch "$mirror" "${pins[i]}=$(alter "${!pins[i]}")"
    expect_fail "altered pin ${pins[i]}" "sha256 ${!pins[i]}"
    expect_absent "altered pin ${pins[i]}" "$n" "$n.part" "${extra[@]}"
    echo "ok   $n: tampered download, tampered cache and altered pin are refused"
done

# 7. The two ConPTY files are pinned on their own: an altered pin leaves no ConPTY files.
for pin in CONPTY_DLL_SHA256 CONPTY_OPENCONSOLE_SHA256; do
    sandbox cache
    run_fetch "$work/offline" "$pin=$(alter "${!pin}")"
    expect_fail "altered pin $pin" "sha256 ${!pin}"
    expect_absent "altered pin $pin" conpty
    echo "ok   altered $pin is refused, no third_party/conpty"
done

echo "fetch-selftest: ok"
