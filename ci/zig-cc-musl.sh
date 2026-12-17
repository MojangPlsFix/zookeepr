#!/usr/bin/env bash
# C compiler for the static musl build (`just build-musl`): `zig cc` for x86_64-linux-musl. The `cc` crate adds the
# Rust triple as `--target=x86_64-unknown-linux-musl`, which zig cannot parse (it wants `x86_64-linux-musl`), so that
# flag is dropped and zig's own `-target` is used instead.
set -euo pipefail
args=()
for a in "$@"; do
    [[ $a == --target=* ]] || args+=("$a")
done
exec zig cc -target x86_64-linux-musl "${args[@]}"
