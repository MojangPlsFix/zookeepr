#!/usr/bin/env bash
# Fedora images without libEGL (mesa-libEGL, libglvnd-egl) cannot load wgpu's GL backend, which `just ui-soft-gl`
# needs. Without sudo, this downloads the two RPMs and extracts them into target/egl/ (or $1). With the packages
# installed system-wide (`sudo dnf install mesa-libEGL libglvnd-egl`) it is unnecessary.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/egl}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
(cd "$tmp" && dnf download --arch x86_64 mesa-libEGL libglvnd-egl >/dev/null)
mkdir -p "$out"
for rpm in "$tmp"/*.rpm; do
    rpm2cpio "$rpm" >"$rpm.cpio"
    7z x -y "-o$out" "$rpm.cpio" >/dev/null 2>&1 || true # ignores the .build-id absolute symlinks
done
test -e "$out/usr/lib64/libEGL.so.1" && test -e "$out/usr/share/glvnd/egl_vendor.d/50_mesa.json"
echo "egl ok: $out"
