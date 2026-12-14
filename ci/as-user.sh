#!/usr/bin/env bash
# Runs a command as an unprivileged user from a root container job (ROADMAP M1.B1): permission and sandbox tests
# (E2E-11 `sandbox_denied`, the DACL/mode checks) mean nothing as root, which ignores file modes.
#   ci/as-user.sh <user> <command> [args…]
# The workspace is handed to <user>; the root install of the Rust toolchain and cargo tools stays where it is
# (CARGO_HOME/RUSTUP_HOME are pinned to the invoking HOME first) and RUSTUP_TOOLCHAIN keeps rustup from installing the
# targets of rust-toolchain.toml into a directory <user> cannot write. A non-root caller runs the command directly.
set -euo pipefail

user=${1:?usage: ci/as-user.sh <user> <command> [args…]}
shift
if [[ $(id -u) -ne 0 ]]; then exec "$@"; fi

export CARGO_HOME=${CARGO_HOME:-$HOME/.cargo} RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}
if [[ -z ${RUSTUP_TOOLCHAIN:-} ]]; then
    RUSTUP_TOOLCHAIN=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$(dirname "$0")/../rust-toolchain.toml")
    export RUSTUP_TOOLCHAIN
fi
home=$(getent passwd "$user" | cut -d: -f6)
[[ -n $home ]] || { echo "as-user: no such user: $user" >&2; exit 1; }
chown -R "$user": "$(dirname "$0")/.."
exec setpriv --reuid "$user" --regid "$user" --init-groups env HOME="$home" USER="$user" LOGNAME="$user" "$@"
