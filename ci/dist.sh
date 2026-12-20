#!/usr/bin/env bash
# `just dist` on Linux (M5.B1, D55; PLAN §Release artifacts): release-builds the glibc `zookeepr-app` and the static musl
# `zookeepr`, packs target/dist/zookeepr-<ver>-linux-x86_64.tar.gz (AC-PKG-04), copies the musl core to
# target/dist/linux/zookeepr (the Windows zip's `linux\zookeepr`, AC-PKG-02) and writes target/dist/SHA256SUMS.
# The Windows side is ci/dist-win.ps1. Every input must exist: a missing icon (M5.B5, `assets/icons/`) or install file
# (M5.B2, `dist/`) fails naming it.
set -euo pipefail
cd "$(dirname "$0")/.."

ver=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[[ -n $ver ]] || { echo "dist: no [workspace.package] version in Cargo.toml" >&2; exit 1; }
name="zookeepr-$ver-linux-x86_64"
out=target/dist
hicolor_sizes=(16 24 32 48 64 128 256) # ui-spec.toml metrics.logo.hicolor_sizes

need() {
    local missing=0 f
    for f in "$@"; do
        if [[ ! -f $f ]]; then
            echo "dist: $f is missing ($(hint "$f"))" >&2
            missing=1
        fi
    done
    return "$missing"
}
hint() {
    case $1 in
    assets/icons/*) echo 'the icon assets of M5.B5: `just icons`' ;;
    dist/*) echo 'the install files of M5.B2' ;;
    *) echo 'part of the repository' ;;
    esac
}
icons=(assets/icons/hicolor/scalable/apps/zookeepr.svg)
for n in "${hicolor_sizes[@]}"; do icons+=("assets/icons/hicolor/${n}x$n/apps/zookeepr.png"); done
# Checked before the (long) build, so a missing asset fails at once.
need "${icons[@]}" dist/install.sh dist/zookeepr.desktop LICENSE THIRD-PARTY-NOTICES

just build-musl
cargo build --release --locked -p zookeepr-app
app=target/release/zookeepr-app
cli=target/x86_64-unknown-linux-musl/release/zookeepr
for bin in "$app" "$cli"; do
    got=$("$bin" --version)
    # The CLI prints its build, `<ver>+<hash8>` of its bytes (AC-CLI-15, M5.D1); the app its version.
    build=''; [[ $bin == "$cli" ]] && build='\+[0-9a-f]{8}'
    [[ $got =~ ^"$(basename "$bin") $ver"$build$ ]] || { echo "dist: $bin --version printed '$got', expected '$(basename "$bin") $ver${build:++<hash8>}'" >&2; exit 1; }
done

rm -rf "$out"
stage="$out/stage/$name"
mkdir -p "$stage/bin" "$stage/share/applications" "$stage/share/icons" "$out/linux"
install -m 0755 "$app" "$cli" "$stage/bin/"
install -m 0644 dist/zookeepr.desktop "$stage/share/applications/zookeepr.desktop"
install -m 0755 dist/install.sh "$stage/install.sh"
cp -R assets/icons/hicolor "$stage/share/icons/hicolor"
install -m 0644 LICENSE THIRD-PARTY-NOTICES "$stage/"
cp -R licenses "$stage/licenses"
install -m 0755 "$cli" "$out/linux/zookeepr"

# Reproducible: entries sorted, owned by root, dated at the commit.
epoch=$(git log -1 --format=%ct 2>/dev/null || echo 0)
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$epoch" -C "$out/stage" -cf - "$name" | gzip -n -9 >"$out/$name.tar.gz"
rm -rf "$out/stage"
python3 ci/dist-manifest.py "$out/$name.tar.gz"
(cd "$out" && sha256sum -- "$name.tar.gz" >SHA256SUMS && sha256sum -c SHA256SUMS)
echo "dist: $out/$name.tar.gz, $out/linux/zookeepr, $out/SHA256SUMS"
