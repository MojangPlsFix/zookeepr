#!/usr/bin/env bash
# No tracked file keeps a conflict marker of a merge: git commits a file with one once it is staged, and a text file
# has no compiler that notices (`zookeepr skill` printed them, alpha 6 review round 3). docs/RULES.md `merge-markers`.
set -euo pipefail
if git grep -nIE '^(<<<<<<<|>>>>>>>) '; then
    echo "merge-markers: a merge was committed half resolved (lines above)" >&2
    exit 1
fi
