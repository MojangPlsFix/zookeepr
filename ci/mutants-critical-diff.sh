#!/usr/bin/env bash
# The diff a pull request's mutation run judges: `git diff <args…>` cut to the modules of ci/mutants-critical.txt
# (DECISIONS 2026-12-25 "Development speed"). cargo-mutants' own `--file` adds to `examine_globs` instead of narrowing it.
#   ci/mutants-critical-diff.sh BASE...HEAD
set -euo pipefail
cd "$(dirname "$0")/.."
(($#)) || { echo "usage: $0 <git diff args…>" >&2; exit 64; }
mapfile -t specs < <(sed -E 's/[[:space:]]*(#.*)?$//; /^$/d; s/^/:(glob)/' ci/mutants-critical.txt)
# Without a pathspec git would print the whole diff.
((${#specs[@]})) || { echo "mutants-critical-diff: ci/mutants-critical.txt names no module" >&2; exit 1; }
exec git diff "$@" -- "${specs[@]}"
