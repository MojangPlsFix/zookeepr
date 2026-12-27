#!/usr/bin/env bash
# The released `zookeepr` for Linux that `tests/going_back.rs` runs on this build's state (ZOOKEEPR_PREVIOUS_BIN).
#   ci/previous-release.sh <dir>     downloads it into <dir>, checks it against the release's SHA256SUMS and prints its path
# It is the newest published release whose tag is not the commit under test: on the day of a release that is the one
# before it. GH_TOKEN, where set, is used for the API.
set -euo pipefail

dir=${1:?usage: ci/previous-release.sh <dir>}
repo=${GITHUB_REPOSITORY:-MojangPlsFix/zookeepr}
under_test=${GITHUB_SHA:-$(git rev-parse HEAD)}
api() {
    curl -fsSL ${GH_TOKEN:+-H "Authorization: Bearer $GH_TOKEN"} "$@"
}

releases=$(api "https://api.github.com/repos/$repo/releases?per_page=10")
previous=
for tag in $(grep -o '"tag_name": *"[^"]*"' <<<"$releases" | cut -d'"' -f4); do
    commit=$(api -H "Accept: application/vnd.github.sha" "https://api.github.com/repos/$repo/commits/$tag")
    if [[ $commit != "$under_test" ]]; then
        previous=$tag
        break
    fi
done
[[ -n $previous ]] || { echo "previous-release: $repo has no release before $under_test" >&2; exit 1; }

archive=zookeepr-${previous#v}-linux-x86_64.tar.gz
mkdir -p "$dir"
cd "$dir"
for file in "$archive" SHA256SUMS; do
    curl -fsSL -o "$file" "https://github.com/$repo/releases/download/$previous/$file"
done
grep -F "  $archive" SHA256SUMS | sha256sum -c - >&2
tar -xzf "$archive" --strip-components=1
# The tests run as another user.
chmod -R a+rX .
echo "$PWD/bin/zookeepr"
