#!/usr/bin/env bash
# The part of the CI cache key that says which compiled dependencies fit (.github/actions/rust-cache): the external
# packages of Cargo.lock, the `[profile]` tables, .cargo/config.toml, the toolchain and the environment that changes a
# profile. Not the workspace's own crates: their targets, features and version change with every pull request, and at
# worst a few dependencies compile again.
#   ci/cache-key.sh              prints 16 hex digits
#   ci/cache-key.sh --selftest   what changes it and what does not, on a scratch copy
set -euo pipefail

key() { # key DIR
    {
        tr -d '\r' <"$1/Cargo.lock" | awk 'BEGIN { RS = ""; ORS = "\n\n" } /\nsource = /'
        # The tables from the first `[profile…]` on (`[patch]` follows them).
        tr -d '\r' <"$1/Cargo.toml" | sed -n '/^\[profile/,$p'
        tr -d '\r' <"$1/.cargo/config.toml"
        tr -d '\r' <"$1/rust-toolchain.toml"
        env | grep -E '^(CARGO_PROFILE_|CARGO_INCREMENTAL=|CARGO_ENCODED_RUSTFLAGS=|RUSTFLAGS=)' | LC_ALL=C sort || true
    } | sha256sum | cut -c1-16
}

root=$(cd "$(dirname "$0")/.." && pwd)
if [[ ${1:-} != --selftest ]]; then
    key "$root"
    exit
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
bad=0
fresh() {
    mkdir -p "$work/.cargo"
    cp "$root/Cargo.lock" "$root/Cargo.toml" "$root/rust-toolchain.toml" "$work/"
    cp "$root/.cargo/config.toml" "$work/.cargo/"
}
expect() { # expect same|other WHAT FILE SED
    fresh
    sed -i -E "$4" "$work/$3"
    ! cmp -s "$work/$3" "$root/$3" || { echo "cache-key: selftest: $2: the edit changed nothing" >&2; bad=1; }
    local got=other
    [[ $(key "$work") != "$(key "$root")" ]] || got=same
    [[ $got == "$1" ]] || { echo "cache-key: selftest: $2 gives the $got key, want the $1 one" >&2; bad=1; }
}
expect same "a new workspace version" Cargo.lock '/^name = "zookeepr/{n;s/"[^"]*"/"9.9.9"/}'
expect same "a new version in Cargo.toml" Cargo.toml 's/^version = .*/version = "9.9.9"/'
expect other "a bumped dependency" Cargo.lock '/^name = "serde"$/{n;s/"[^"]*"/"9.9.9"/}'
expect other "another profile" Cargo.toml '/^\[profile\.dev/,/^$/s/^debug = .*/debug = 2/'
expect other "another toolchain" rust-toolchain.toml 's/^channel = .*/channel = "9.9.9"/'
[[ $(CARGO_PROFILE_DEV_DEBUG=9 key "$root") != "$(key "$root")" ]] || { echo "cache-key: selftest: a profile variable does not count" >&2; bad=1; }
((bad)) || echo "cache-key: selftest ok"
exit "$bad"
