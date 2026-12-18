#!/usr/bin/env bash
# `just bindings-check` (ROADMAP M0.B5a, M0.B5b; AC-BUILD-06, AC-VT-10): fails when the committed
# crates/ghostty-vt-sys/src/bindings_{linux,windows}.rs differ from a fresh `just bindgen` run into a temp dir.
# Needs what `just bindgen` needs (libclang, bindgen-cli at the justfile pin, the headers from `just fetch`) plus
# rustfmt, which formats bindgen's output with the repository's rustfmt.toml (ci/bindgen.sh runs from the repo root).
set -euo pipefail
cd "$(dirname "$0")/.."

: "${BINDGEN_CLI_VERSION:?run through just (the pins live in the justfile)}"
committed=crates/ghostty-vt-sys/src

command -v bindgen >/dev/null || { echo "bindings-check: bindgen-cli is missing: just install-tools" >&2; exit 1; }
have=$(bindgen --version)
[[ $have == "bindgen $BINDGEN_CLI_VERSION" ]] \
    || { echo "bindings-check: $have, expected bindgen $BINDGEN_CLI_VERSION: just install-tools" >&2; exit 1; }
# Without rustfmt bindgen writes one unformatted line and every file "differs".
rustfmt --version >/dev/null 2>&1 || { echo "bindings-check: rustfmt is missing (rustup component add rustfmt)" >&2; exit 1; }

fresh=$(mktemp -d)
trap 'rm -rf "$fresh"' EXIT
ci/bindgen.sh "$fresh"

status=0
for f in bindings_linux.rs bindings_windows.rs; do
    if ! diff -u "$committed/$f" "$fresh/$f"; then
        echo "bindings-check: $committed/$f is stale: run \`just bindgen\` and commit the result" >&2
        status=1
    fi
done
((status == 0)) && echo "bindings-check: ok ($committed/bindings_linux.rs, bindings_windows.rs match bindgen $BINDGEN_CLI_VERSION)"
exit "$status"
