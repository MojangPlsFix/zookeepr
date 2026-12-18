#!/usr/bin/env bash
# The hash of what the Linux CI images (ci/images/linux/Dockerfile) are built from: the Dockerfile, ci/provision-linux.sh
# and its package lists. ci-image.yml bakes it into /etc/zk-ci-inputs; ci.yml checks it.
#   ci/image-inputs.sh            print the hash of this checkout's inputs
#   ci/image-inputs.sh --check    inside a CI image: fail unless the image was built from this checkout's inputs (an
#                                 input changed: push it so ci-image.yml publishes, then pin the new digests in ci.yml)
set -euo pipefail
cd "$(dirname "$0")/.."

files=(ci/images/linux/Dockerfile ci/provision-linux.sh ci/apt-packages.txt ci/images/linux/packages.txt ci/runtime-packages.txt)
hash=$(sha256sum "${files[@]}" | sha256sum | cut -d' ' -f1)

case ${1:-} in
"") echo "$hash" ;;
--check)
    baked=$(cat /etc/zk-ci-inputs 2>/dev/null || echo none)
    if [[ $baked != "$hash" ]]; then
        echo "image-inputs: this image was built from inputs $baked, the checkout has $hash (${files[*]})." >&2
        echo "image-inputs: push the change (ci-image.yml publishes the images) and pin the new digests in ci.yml" >&2
        exit 1
    fi
    echo "image-inputs: ok ($hash)"
    ;;
*) echo "usage: $0 [--check]" >&2; exit 64 ;;
esac
