#!/usr/bin/env bash
# The clean Ubuntu 22.04 smoke of the Linux binaries (AC-BUILD-12, AC-BUILD-15; M0.B6, M5.B1, M5.B4), shared by ci.yml
# `smoke-2204` and release.yml `smoke-linux`, which run in the bare `ci-linux-smoke` image in this order:
#   ci/smoke-2204.sh cli <dir> [ver]   <dir>/bin/zookeepr (static musl) runs `--version` before any package is installed
#   ci/smoke-2204.sh packages <list>   apt-get install a package list (ci/runtime-packages.txt, then
#                                      ci/smoke-display-packages.txt for the UI smoke)
#   ci/smoke-2204.sh app <dir> [ver]   <dir>/bin/zookeepr-app `--version`, every library resolves, no GLIBC_ symbol
#                                      above the 2.35 baseline
# The UI smoke itself is ci/smoke-display.sh <dir>/bin/zookeepr-app. `ver` checks the printed version.
set -euo pipefail

version() {
    local bin=$1 ver=${2:-} got
    got=$("$bin" --version)
    echo "$got"
    # The CLI prints its build, `<ver>+<hash8>` of its bytes (AC-CLI-15, M5.D1); the app its version.
    local build=''
    [[ $(basename "$bin") == zookeepr ]] && build='\+[0-9a-f]{8}'
    if [[ -n $ver && ! $got =~ ^"$(basename "$bin") $ver"$build$ ]]; then
        echo "smoke-2204: $bin --version printed '$got', expected '$(basename "$bin") $ver${build:++<hash8>}'" >&2
        exit 1
    fi
}

case ${1:-} in
cli)
    bin=${2:?usage: ci/smoke-2204.sh cli <dir> [ver]}/bin/zookeepr
    version "$bin" "${3:-}"
    out=$(ldd "$bin" 2>&1 || true)
    if ! grep -qE 'not a dynamic executable|statically linked' <<<"$out"; then
        echo "smoke-2204: zookeepr is not statically linked: $out" >&2
        exit 1
    fi
    ;;
packages)
    list=${2:?usage: ci/smoke-2204.sh packages <list>}
    packages=$(sed 's/#.*//' "$list" | tr -s ' \t\n' ' ')
    echo "packages ($list): $packages"
    export DEBIAN_FRONTEND=noninteractive
    apt-get -o Acquire::Retries=3 update
    # shellcheck disable=SC2086
    apt-get -o Acquire::Retries=3 install -y --no-install-recommends $packages
    ;;
app)
    bin=${2:?usage: ci/smoke-2204.sh app <dir> [ver]}/bin/zookeepr-app
    version "$bin" "${3:-}"
    if ldd "$bin" | grep 'not found'; then
        echo "smoke-2204: zookeepr-app has libraries that ci/runtime-packages.txt does not provide" >&2
        exit 1
    fi
    max=$(objdump -T "$bin" | grep -oE 'GLIBC_[0-9]+(\.[0-9]+)*' | sed 's/^GLIBC_//' | sort -V | tail -n 1)
    echo "highest GLIBC_ symbol version in zookeepr-app: ${max:-none}"
    if [ -n "$max" ] && [ "$(printf '%s\n2.35\n' "$max" | sort -V | tail -n 1)" != "2.35" ]; then
        echo "smoke-2204: zookeepr-app needs glibc $max, above the 2.35 baseline" >&2
        exit 1
    fi
    ;;
*)
    echo "usage: ci/smoke-2204.sh cli <dir> [ver] | packages <list> | app <dir> [ver]" >&2
    exit 64
    ;;
esac
