# Git from the kernel.org tarball for the INT-06 `git-matrix` of e2e-nightly.yml (ROADMAP M2.B1, testing/E2E.md §4.1,
# §5.2). One build per pinned version; the tarball is refused unless its SHA-256 matches the pin below.
#
#   docker build -f ci/images/git/Dockerfile --build-arg GIT_VERSION=2.31.8 --target dist --output type=local,dest=out ci/images/git
#       → out/opt/git (what the `git-matrix` job unpacks into the Linux CI container and puts first on PATH)
#   docker build -f ci/images/git/Dockerfile --build-arg GIT_VERSION=2.31.8 -t zk-git:2.31.8 ci/images/git
#       → the CI base image with that git on PATH, for a local run
#
# The pins are the matrix: `just ci-lint` (rule `e2e-nightly-shape`) requires the `git` matrix of e2e-nightly.yml to be
# exactly the labels of the `case` below plus `distro` (Ubuntu 22.04's git). A bump is a PR that changes a pin and
# passes one dispatched nightly (E2E.md §5.2). 2.31.8 is the minimum (newline porcelain), 2.36.6 the first `-z` form,
# `latest` the pinned latest stable.
#
# Built without curl, expat, gettext, Tcl/Tk, Perl, Python and Rust: the suites use local repositories only, and the result
# needs nothing beyond the base image's libc and zlib at run time.
ARG BASE=ubuntu:22.04@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb

FROM ${BASE} AS build
ARG GIT_VERSION
RUN set -eu; \
    case "$GIT_VERSION" in \
    2.31.8) sha=c7a0c77fa63de669494b10a6b2a7f85d1e9ba69add501c89e035a36ded14d1d5 ;; \
    2.36.6) sha=3a54356dd0a6b23d7d0742952d5c86958ad8f797cbe41bd1952bc83ec429ea94 ;; \
    latest) GIT_VERSION=2.56.1 sha=f0b0bf89264b9bd2e1c640363e7529643989da76281600473c50745cd34a607f ;; \
    *) echo "git $GIT_VERSION is not pinned in ci/images/git/Dockerfile" >&2; exit 1 ;; \
    esac; \
    export DEBIAN_FRONTEND=noninteractive; \
    apt-get -o Acquire::Retries=3 update; \
    apt-get -o Acquire::Retries=3 install -y --no-install-recommends ca-certificates curl gcc libc6-dev make xz-utils zlib1g-dev; \
    for host in cdn.kernel.org www.kernel.org; do \
        curl --fail --location --silent --show-error --retry 3 --connect-timeout 20 -o /tmp/git.tar.xz \
            "https://${host}/pub/software/scm/git/git-${GIT_VERSION}.tar.xz" && break; \
    done; \
    echo "${sha}  /tmp/git.tar.xz" | sha256sum --check --strict -; \
    mkdir /tmp/src; tar -C /tmp/src --strip-components=1 -xJf /tmp/git.tar.xz; \
    make -C /tmp/src -j"$(nproc)" prefix=/opt/git NO_CURL=1 NO_EXPAT=1 NO_GETTEXT=1 NO_TCLTK=1 NO_PERL=1 \
        NO_PYTHON=1 NO_OPENSSL=1 NO_RUST=1 NO_INSTALL_HARDLINKS=1 install; \
    /opt/git/bin/git --version | grep -qx "git version ${GIT_VERSION}"

FROM scratch AS dist
COPY --from=build /opt/git /opt/git

FROM ${BASE} AS image
COPY --from=build /opt/git /opt/git
ENV PATH=/opt/git/bin:$PATH
