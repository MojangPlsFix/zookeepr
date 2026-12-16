# The Linux CI images (ROADMAP M1.B1, testing/E2E.md §5.2), published to ghcr.io by .github/workflows/ci-image.yml
# and pinned by digest in .github/workflows/ci.yml (`just ci-lint` checks the pins).
#
#   target `ci` (the default): ubuntu 22.04 (glibc 2.35, the runtime baseline), the GPUI build dependencies, the
#     runtime libraries, lavapipe (Vulkan on llvmpipe) and llvmpipe GL for the headless UI suites, `dbus-daemon`, the
#     shells and the process tools the int and e2e suites need. Every Linux job of ci.yml but smoke-2204 runs in it.
#   target `smoke`: the bare base plus objdump, curl, git and jq, for smoke-2204 (no toolchain, no build libraries;
#     the job installs ci/runtime-packages.txt itself).
#
#   docker build -f ci/images/linux/Dockerfile -t zk-ci:22.04 ci
#   docker run --rm -it -v "$PWD":/work -w /work zk-ci:22.04
#
# The package set is defined once, in ci/provision-linux.sh and its lists. /etc/zk-ci-inputs holds the hash of those
# inputs (ci/image-inputs.sh): the `linux` and `smoke-2204` jobs fail when the pinned image was built from other inputs.
# Zig, Rust and cargo-nextest are installed by the workflow (pinned in ci.yml and rust-toolchain.toml), not baked in.
ARG INPUTS_SHA256=local
FROM ubuntu:22.04@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb AS base

FROM base AS smoke
ARG INPUTS_SHA256
RUN apt-get -o Acquire::Retries=3 update \
    && DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=3 install -y --no-install-recommends binutils ca-certificates curl git jq \
    && rm -rf /var/lib/apt/lists/* \
    && echo "$INPUTS_SHA256" >/etc/zk-ci-inputs

FROM base AS ci
ARG INPUTS_SHA256
COPY apt-packages.txt provision-linux.sh runtime-packages.txt /ci/
COPY images/linux/packages.txt /ci/images/linux/packages.txt
RUN /ci/provision-linux.sh && rm -rf /ci && echo "$INPUTS_SHA256" >/etc/zk-ci-inputs

# The suites run as `zk`, created by the provisioning script (permission tests behave differently as root).
USER zk
WORKDIR /home/zk
