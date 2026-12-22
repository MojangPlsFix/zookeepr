#!/usr/bin/env bash
# The GitHub Release body for version <ver> (M5.B1, AC-PKG-06): its `## [<ver>]` section of CHANGELOG.md, then the
# Linux runtime packages (ci/runtime-packages.txt). Fails when CHANGELOG.md has no such section or it has no short summary.
#   ci/release-notes.sh <ver>
set -euo pipefail
cd "$(dirname "$0")/.."
ver=${1:?usage: ci/release-notes.sh <version>}

section=$(python3 ci/release-changes.py section "$ver")
packages=$(sed 's/#.*//' ci/runtime-packages.txt | tr -s ' \t\n' ' ' | sed 's/^ //; s/ $//')

printf '%s\n\n' "$section"
cat <<EOF
### Install requirements

- **Windows 10 22H2 or Windows 11** (x64). The build is unsigned: SmartScreen may ask you to confirm (More info → Run anyway).
- **Linux** (x86_64, glibc 2.35 or later, X11 or Wayland). On Ubuntu 22.04 and later:
  \`sudo apt install $packages\`, plus a Vulkan driver (\`mesa-vulkan-drivers\` or your GPU vendor's).

Verify a download with \`sha256sum -c SHA256SUMS --ignore-missing\`.
EOF
