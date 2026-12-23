#!/usr/bin/env bash
# Crate boundary rules (D14, AC-BUILD-08, AC-BUILD-02), checked on `cargo tree`. Every violation prints
#   boundary-check: FAIL rule <name>: <what>
# to stderr; the exit status is 1 when any rule failed (all rules run, so one run shows every violation).
#
#   ci/boundary-check.sh             check the tree
#   ci/boundary-check.sh --selftest  append each ci/boundary-fixtures/*.toml to a manifest of a scratch copy of the
#                                    tree and require the check to fail naming the fixture's rule
#
# Rules: app-no-core, app-no-ureq, proto-pure, tls-stack (AC-BUILD-09), vt-sys-only-vt, testkit-not-in-release, no-tokio.
# BOUNDARY_CARGO_FLAGS replaces the default `--locked` (the self-test uses `--offline`: a fixture changes the lock).
set -euo pipefail
cd "$(dirname "$0")/.."

flags=${BOUNDARY_CARGO_FLAGS---locked}
failed=0

fail() {
    echo "boundary-check: FAIL rule $1: $2" >&2
    failed=1
}

# names ARGS…: the sorted unique package names of `cargo tree ARGS…` (one `name vX (path)` line per package).
names() {
    local out="" t
    # Each shipped target separately (as deny.toml does): `--target all` would union target-gated edges that never
    # coexist, e.g. zbus's Windows-only uds_windows under the Linux-only gpui_platform_linux, or wasm-only tokio.
    for t in x86_64-unknown-linux-gnu x86_64-unknown-linux-musl x86_64-pc-windows-msvc; do
        # shellcheck disable=SC2086 # $flags is a word list on purpose
        out+=$(cargo tree $flags --target "$t" --all-features --prefix none --format '{p}' "$@") \
            || { echo "boundary-check: \`cargo tree $*\` failed" >&2; exit 2; }
        out+=$'\n'
    done
    awk 'NF { print $1 }' <<<"$out" | sort -u
}

# forbid RULE WHAT TREE_NAMES NAME…: fail RULE for each NAME present in TREE_NAMES.
forbid() {
    local rule=$1 what=$2 tree=$3 n
    shift 3
    for n in "$@"; do
        if grep -qx -- "$n" <<<"$tree"; then
            fail "$rule" "$what contains \`$n\`"
        fi
    done
}

check() {
    local tree n

    tree=$(names -p zookeepr-app -e normal,build)
    forbid app-no-core "cargo tree -p zookeepr-app -e normal,build" "$tree" zookeepr
    forbid app-no-ureq "cargo tree -p zookeepr-app -e normal,build" "$tree" ureq uds_windows

    tree=$(names -p zookeepr-proto)
    forbid proto-pure "cargo tree -p zookeepr-proto" "$tree" \
        ghostty-vt-sys zookeepr-vt ureq rustls aws-lc-rs ring rustix windows-sys uds_windows

    # One TLS stack in the core: ureq and rustls on aws-lc-rs, for each shipped target.
    tree=$(names -p zookeepr -e normal,build)
    for n in ureq rustls aws-lc-rs; do
        grep -qx -- "$n" <<<"$tree" || fail tls-stack "cargo tree -p zookeepr -e normal,build lacks \`$n\`"
    done
    forbid tls-stack "cargo tree -p zookeepr -e normal,build" "$tree" ring openssl openssl-sys native-tls

    # Direct dependents of ghostty-vt-sys over every edge kind: only zookeepr-vt.
    tree=$(names --workspace -e normal,build,dev -i ghostty-vt-sys --depth 1)
    while read -r n; do
        [[ $n == ghostty-vt-sys || $n == zookeepr-vt ]] || fail vt-sys-only-vt "\`$n\` depends on ghostty-vt-sys (only zookeepr-vt may)"
    done <<<"$tree"

    # The inverted tree of the testkit is the testkit itself plus whatever reaches it through a normal or build edge.
    tree=$(names --workspace -e normal,build -i zookeepr-testkit)
    while read -r n; do
        [[ $n == zookeepr-testkit ]] || fail testkit-not-in-release "\`$n\` depends on zookeepr-testkit through a normal or build edge (dev-dependencies only)"
    done <<<"$tree"

    tree=$(names --workspace -e normal,build,dev)
    forbid no-tokio "the workspace dependency graph" "$tree" tokio
}

selftest() {
    local fixtures=ci/boundary-fixtures fx rule crate log n=0
    scratch=$(mktemp -d)
    trap 'rm -rf "$scratch"' EXIT
    rsync -a --exclude /target --exclude /third_party --exclude /.git --exclude '/mutants.out*' ./ "$scratch"/

    export BOUNDARY_CARGO_FLAGS=--offline
    log=$scratch/log
    if ! (cd "$scratch" && ci/boundary-check.sh) >"$log" 2>&1; then
        cat "$log" >&2
        echo "boundary-check: selftest: the unmodified tree must pass" >&2
        exit 1
    fi

    for fx in "$fixtures"/*.toml; do
        rule=$(sed -n 's/^# rule: *//p' "$fx")
        crate=$(sed -n 's/^# crate: *//p' "$fx")
        [[ -n $rule && -d crates/$crate ]] || { echo "boundary-check: $fx needs '# rule:' and '# crate:' headers" >&2; exit 1; }
        cp "$scratch/crates/$crate/Cargo.toml" "$scratch/Cargo.toml.orig"
        cat "$fx" >>"$scratch/crates/$crate/Cargo.toml"
        if (cd "$scratch" && ci/boundary-check.sh) >"$log" 2>&1; then
            echo "boundary-check: selftest: $fx did not make the check fail" >&2
            exit 1
        fi
        grep -q "FAIL rule $rule:" "$log" \
            || { cat "$log" >&2; echo "boundary-check: selftest: $fx failed without naming rule $rule" >&2; exit 1; }
        cp "$scratch/Cargo.toml.orig" "$scratch/crates/$crate/Cargo.toml"
        n=$((n + 1))
    done
    [[ $n -gt 0 ]] || { echo "boundary-check: selftest: no fixtures in $fixtures" >&2; exit 1; }
    echo "boundary-check: selftest ok ($n fixtures fail as expected)"
}

case ${1:-} in
"") check ;;
--selftest) selftest; exit 0 ;;
*) echo "usage: $0 [--selftest]" >&2; exit 64 ;;
esac

if [[ $failed -ne 0 ]]; then
    exit 1
fi
echo "boundary-check: ok"
