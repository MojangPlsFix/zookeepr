# The Linux CI image (ROADMAP M1.B1, testing/E2E.md §5.2): ubuntu 22.04 (glibc 2.35, the runtime baseline), the GPUI
# build dependencies, lavapipe (Vulkan on llvmpipe) and llvmpipe GL for the headless UI suites, `dbus-daemon`, the
# shells and the process tools the int and e2e suites need.
#
#   docker build -f ci/images/linux/Dockerfile -t zk-ci:22.04 ci
#   docker run --rm -it -v "$PWD":/work -w /work zk-ci:22.04
#
# The digest must equal the `container:` of the Linux jobs in .github/workflows/ci.yml (`just ci-lint` checks it).
# CI runs the same ci/provision-linux.sh in that container, so the package set is defined once. Zig, Rust and
# cargo-nextest are installed by the workflow (pinned in ci.yml and rust-toolchain.toml), not baked in.
FROM ubuntu:22.04@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb

COPY apt-packages.txt provision-linux.sh /ci/
COPY images/linux/packages.txt /ci/images/linux/packages.txt
RUN /ci/provision-linux.sh && rm -rf /ci

# The suites run as `zk`, created by the provisioning script (permission tests behave differently as root).
USER zk
WORKDIR /home/zk
