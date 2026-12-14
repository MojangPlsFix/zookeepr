#!/usr/bin/env bash
# Fedora on this WSL box has no libEGL (mesa-libEGL, libglvnd-egl), so wgpu's GL backend cannot
# load. Without sudo, download the two RPMs and extract them into .egl/ for the `soft` config.
# With the packages installed system-wide (`sudo dnf install mesa-libEGL libglvnd-egl`) this is
# unnecessary.
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
(cd "$tmp" && dnf download --arch x86_64 mesa-libEGL libglvnd-egl >/dev/null)
mkdir -p .egl
for rpm in "$tmp"/*.rpm; do
  rpm2cpio "$rpm" > "$rpm.cpio"
  7z x -y -o.egl "$rpm.cpio" >/dev/null 2>&1 || true # ignores the .build-id absolute symlinks
done
test -e .egl/usr/lib64/libEGL.so.1 && test -e .egl/usr/share/glvnd/egl_vendor.d/50_mesa.json
echo "egl ok: $(ls .egl/usr/lib64)"
