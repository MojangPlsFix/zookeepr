#!/usr/bin/env bash
# Merge cargo-mutants results and judge the caught ratio (D18a, PLAN §Mutation testing "The 90 % threshold").
#
#   ci/mutants-report.sh [--full-tree N] [dir…]
#
# Each dir is a `mutants.out` directory, or a directory that contains one (e.g. a downloaded `mutants-shard-k`
# artifact). Without arguments: every `mutants.out*` directory in the current directory, then every
# `mutants-shard-*` directory. Writes report.md, report.html and report-outcomes.json (the merged mutant records)
# into ${REPORT_DIR:-.}, prints the summary, and exits 1 when the ratio is below 90 %.
#
#   ratio = (caught + timeout) / (caught + timeout + missed)
#
# This is the only place the threshold lives. Unviable mutants (they do not compile) count on neither side, a
# timeout counts as caught, zero mutants is a pass shown as n/a. The check is done in integers:
# 100 * (caught + timeout) >= 90 * (caught + timeout + missed).
#
# `--full-tree N` judges the N shards of the whole tree (release.yml's `mutation-gate`, mutants-nightly.yml), where
# "nothing" is no pass: it fails unless there are N dirs, each with a readable result whose baseline succeeded, and at
# least one mutant was judged. A PR's diff may hold no mutant, so its merge runs without it.
set -euo pipefail

command -v jq >/dev/null || { echo "mutants-report: jq is required" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
out=${REPORT_DIR:-.}
mkdir -p "$out"
readonly MIN_PERCENT=90

shards=0
if [[ ${1:-} == --full-tree ]]; then
    shards=${2:?--full-tree needs the number of shards}
    shift 2
fi
# Fails the full-tree verdict: there is no ratio to report.
refuse() {
    echo "mutants-report: FAIL, $*" >&2
    printf '# Mutation report\n\n**FAIL**: %s.\n' "$*" >"$out/report.md"
    exit 1
}

# Resolve the outcomes.json files.
dirs=("$@")
if [[ ${#dirs[@]} -eq 0 ]]; then
    shopt -s nullglob
    dirs=(mutants.out* mutants-shard-*)
    shopt -u nullglob
fi
if ((shards)) && [[ ${#dirs[@]} -ne $shards ]]; then refuse "${#dirs[@]} of $shards shard results"; fi
files=()
for d in "${dirs[@]}"; do
    if [[ -f $d/outcomes.json ]]; then
        files+=("$d/outcomes.json")
    elif [[ -f $d/mutants.out/outcomes.json ]]; then
        files+=("$d/mutants.out/outcomes.json")
    else
        # `mutants.out.old` and friends may hold no result; look one level down for artifact layouts only.
        ((shards == 0)) || refuse "shard result $d holds no outcomes.json"
        while IFS= read -r f; do files+=("$f"); done < <(find "$d" -maxdepth 2 -name outcomes.json 2>/dev/null | sort)
    fi
done
if ((shards)); then
    for f in "${files[@]}"; do
        jq -e '.outcomes | type == "array"' "$f" >/dev/null 2>&1 || refuse "shard result $f is unreadable"
        jq -e '[.outcomes[] | select(.scenario == "Baseline") | .summary] == ["Success"]' "$f" >/dev/null ||
            refuse "shard result $f has no successful baseline"
    done
fi
[[ ${#files[@]} -gt 0 ]] || { echo "mutants-report: no outcomes.json found (looked in: ${dirs[*]:-nothing})" >&2; exit 1; }

# One record per mutant: name, file, summary, and the diff path made absolute against its own output dir.
merged=$out/report-outcomes.json
for f in "${files[@]}"; do
    dir=$(cd "$(dirname "$f")" && pwd)
    jq --arg dir "$dir" '[.outcomes[]
        | select(.scenario | type == "object")
        | {name: .scenario.Mutant.name, file: .scenario.Mutant.file, summary: .summary,
           diff: (if .diff_path then ($dir + "/" + .diff_path) else null end)}]' "$f"
done | jq -s 'add // []' >"$merged"

count() { jq --arg s "$1" '[.[] | select(.summary == $s)] | length' "$merged"; }
caught=$(count CaughtMutant)
timeout=$(count Timeout)
missed=$(count MissedMutant)
unviable=$(count Unviable)
good=$((caught + timeout))
judged=$((good + missed))

if [[ $judged -eq 0 ]]; then
    ((shards == 0)) || refuse "no mutant was judged over the whole tree"
    ratio="n/a"
    pass=1
else
    ratio=$(awk -v g="$good" -v j="$judged" 'BEGIN { printf "%.1f %%", 100 * g / j }')
    if ((100 * good >= MIN_PERCENT * judged)); then pass=1; else pass=0; fi
fi
verdict=$([[ $pass -eq 1 ]] && echo PASS || echo FAIL)

# One JSON object per file (sorted by name), counting each outcome.
per_file='group_by(.file)[] | {file: .[0].file,
    caught: ([.[] | select(.summary == "CaughtMutant")] | length),
    timeout: ([.[] | select(.summary == "Timeout")] | length),
    missed: ([.[] | select(.summary == "MissedMutant")] | length),
    unviable: ([.[] | select(.summary == "Unviable")] | length)}'

# Skips with their reasons (file:line<TAB>reason), from the skip-reason checker.
skips=$("$here/check-mutants-skips.sh" --list 2>/dev/null || true)

{
    echo "# Mutation report"
    echo
    echo "**$verdict**: ratio $ratio (threshold $MIN_PERCENT %), over ${#files[@]} result set(s)."
    echo
    echo "| Outcome | Mutants |"
    echo "|---|---:|"
    echo "| caught | $caught |"
    echo "| timeout (counted as caught) | $timeout |"
    echo "| missed | $missed |"
    echo "| unviable (excluded) | $unviable |"
    echo
    echo "## Per file"
    echo
    echo "| File | caught | timeout | missed | unviable |"
    echo "|---|---:|---:|---:|---:|"
    jq -c "$per_file" "$merged" | jq -r '"| `\(.file)` | \(.caught) | \(.timeout) | \(.missed) | \(.unviable) |"'
    echo
    echo "## Missed mutants"
    echo
    if [[ $missed -eq 0 ]]; then
        echo "None."
    else
        jq -r '.[] | select(.summary == "MissedMutant") | "- `\(.name)`" + (if .diff then " (diff: `\(.diff)`)" else "" end)' "$merged"
    fi
    echo
    echo "## Skips"
    echo
    if [[ -z $skips ]]; then
        echo "None."
    else
        while IFS=$'\t' read -r loc reason; do echo "- \`$loc\`: $reason"; done <<<"$skips"
    fi
} >"$out/report.md"

{
    echo '<!doctype html><html><head><meta charset="utf-8"><title>Mutation report</title>'
    echo '<style>body{font:14px/1.4 sans-serif;max-width:60em;margin:2em auto}td,th{padding:.2em .8em;text-align:right}code{background:#eee}</style></head><body>'
    echo "<h1>Mutation report</h1><p><b>$verdict</b>: ratio $ratio (threshold $MIN_PERCENT %), over ${#files[@]} result set(s).</p>"
    echo "<table><tr><th style=\"text-align:left\">Outcome</th><th>Mutants</th></tr>"
    echo "<tr><td style=\"text-align:left\">caught</td><td>$caught</td></tr>"
    echo "<tr><td style=\"text-align:left\">timeout (counted as caught)</td><td>$timeout</td></tr>"
    echo "<tr><td style=\"text-align:left\">missed</td><td>$missed</td></tr>"
    echo "<tr><td style=\"text-align:left\">unviable (excluded)</td><td>$unviable</td></tr></table>"
    echo "<h2>Per file</h2>"
    echo "<table><tr><th style=\"text-align:left\">File</th><th>caught</th><th>timeout</th><th>missed</th><th>unviable</th></tr>"
    jq -c "$per_file" "$merged" | jq -r '"<tr><td style=\"text-align:left\"><code>\(.file | @html)</code></td><td>\(.caught)</td><td>\(.timeout)</td><td>\(.missed)</td><td>\(.unviable)</td></tr>"'
    echo "</table>"
    echo "<h2>Missed mutants</h2>"
    if [[ $missed -eq 0 ]]; then
        echo "<p>None.</p>"
    else
        echo "<ul>"
        jq -r '.[] | select(.summary == "MissedMutant") | "<li><code>\(.name | @html)</code>" + (if .diff then " (diff: <code>\(.diff | @html)</code>)" else "" end) + "</li>"' "$merged"
        echo "</ul>"
    fi
    echo "<h2>Skips</h2>"
    if [[ -z $skips ]]; then
        echo "<p>None.</p>"
    else
        echo "<ul>"
        while IFS=$'\t' read -r loc reason; do
            loc=${loc//&/&amp;}; loc=${loc//</&lt;}; reason=${reason//&/&amp;}; reason=${reason//</&lt;}
            echo "<li><code>$loc</code>: $reason</li>"
        done <<<"$skips"
        echo "</ul>"
    fi
    echo "</body></html>"
} >"$out/report.html"

echo "mutants-report: $verdict, ratio $ratio (caught $caught, timeout $timeout, missed $missed, unviable $unviable)"
echo "mutants-report: wrote $out/report.md, $out/report.html, $out/report-outcomes.json"
[[ $pass -eq 1 ]]
