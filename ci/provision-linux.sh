#!/usr/bin/env bash
# Installs the packages of the Linux CI image (ci/images/linux/Dockerfile) on a bare ubuntu:22.04.
#   ci/provision-linux.sh             everything: the GPUI build dependencies (ci/apt-packages.txt), the tools of
#                                     ci/images/linux/packages.txt (dbus-daemon, shells, procps, strace, iproute2, lavapipe)
#                                     and ci/runtime-packages.txt
#   ci/provision-linux.sh --runtime   only what running the prebuilt test binaries needs: ci/images/linux/packages.txt and
#                                     ci/runtime-packages.txt (the nightly int and e2e jobs: no compiler)
# The Dockerfile runs the full mode at build time (the image ci.yml's Linux jobs run in); e2e-nightly.yml runs it in the
# pinned `ubuntu:22.04@sha256:` container, so the package set is defined once. Also creates the unprivileged user `zk`
# that ci/as-user.sh runs the suites as.
set -euo pipefail
cd "$(dirname "$0")"

sudo=""
if [ "$(id -u)" -ne 0 ]; then sudo="sudo"; fi
export DEBIAN_FRONTEND=noninteractive

packages() { grep -hv '^[[:space:]]*#' "$@" | sed 's/#.*//; /^[[:space:]]*$/d'; }

case ${1:-} in
"") lists=(apt-packages.txt images/linux/packages.txt runtime-packages.txt) ;;
--runtime) lists=(images/linux/packages.txt runtime-packages.txt) ;;
*) echo "usage: $0 [--runtime]" >&2; exit 64 ;;
esac

$sudo apt-get -o Acquire::Retries=3 update
# shellcheck disable=SC2046
$sudo apt-get -o Acquire::Retries=3 install -y --no-install-recommends $(packages "${lists[@]}")
$sudo rm -rf /var/lib/apt/lists/*

# The unprivileged user the suites run as (permission tests mean nothing as root).
id zk >/dev/null 2>&1 || $sudo useradd --create-home --uid 1000 --shell /bin/bash zk
