#!/usr/bin/env bash
# No tracked file keeps a conflict marker of a merge: git commits a file with one once it is staged, and a text file
# has no compiler that notices (`zookeepr skill` printed them, alpha 6 review round 3). Nor is a decision there twice:
# docs/DECISIONS.md merges by keeping both sides (.gitattributes). docs/RULES.md `merge-markers`.
set -euo pipefail
if git grep -nIE '^(<<<<<<<|>>>>>>>) '; then
    echo "merge-markers: a merge was committed half resolved (lines above)" >&2
    exit 1
fi
decisions=docs/DECISIONS.md
[[ -f $decisions ]] || exit 0
twice=$(grep -oE '^\| D[0-9]+[a-z]* \|' "$decisions" | sort | uniq -d | tr -d '| ' | paste -sd ' ')
if [[ -n $twice ]]; then
    echo "merge-markers: $decisions has these decisions twice, as both sides of a merge changed them; keep one row: $twice" >&2
    exit 1
fi
