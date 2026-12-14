#!/usr/bin/env bash
# Installs the packages of the Linux CI image (ci/images/linux/Dockerfile) on a bare ubuntu:22.04: the GPUI build
# dependencies (ci/apt-packages.txt) and the runtime tools the int and e2e suites drive (ci/images/linux/packages.txt:
# dbus-daemon, procps, strace, iproute2). The Dockerfile runs this script at build time; the `int-linux` and
# `e2e-linux` jobs run it in the pinned `ubuntu:22.04@sha256:` container, so both see the same package set.
set -euo pipefail
cd "$(dirname "$0")"

sudo=""
if [ "$(id -u)" -ne 0 ]; then sudo="sudo"; fi
export DEBIAN_FRONTEND=noninteractive

packages() { grep -hv '^[[:space:]]*#' "$@" | sed '/^[[:space:]]*$/d'; }

$sudo apt-get update
# shellcheck disable=SC2046
$sudo apt-get install -y --no-install-recommends $(packages apt-packages.txt images/linux/packages.txt)
$sudo rm -rf /var/lib/apt/lists/*

# The unprivileged user the suites run as (ci/as-user.sh; permission tests mean nothing as root).
id zk >/dev/null 2>&1 || $sudo useradd --create-home --uid 1000 --shell /bin/bash zk
