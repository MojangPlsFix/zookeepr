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
# `--full-tree N` judges the N shards of a weekly run (release.yml's `mutation-gate`, mutants-weekly.yml), where "nothing"
# is no pass: it fails unless there are N dirs, each with a readable result whose baseline succeeded and a plan.json
# (ci/mutants-plan.py), the plans are the N shards of one run, and every mutant they name has its result. The critical modules, tested
# whole, and the week's part of the others are judged apart, so that neither covers for the other, and both must hold mutants. A part
# must also be better than 90 % by three standard deviations of a sample of its size: from a tree below 90 % one in
# seven hundred would pass. The ratio shown is the whole tree's, the part counted as often as there are parts.
# A PR's diff may hold no mutant, so its merge runs without all this.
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
        plan=$(dirname "$f")/plan.json
        [[ -f $plan ]] || refuse "shard result $f has no plan.json"
        untested=$(jq --slurpfile plan "$plan" '[.outcomes[].scenario | objects | .Mutant.name] as $done
            | $plan[0].mutants | map(.name) - $done | length' "$f") || refuse "shard result $f or its plan is unreadable"
        ((untested == 0)) || refuse "shard result $f lacks $untested of the mutants it was given"
    done
    plans=$(for f in "${files[@]}"; do cat "$(dirname "$f")/plan.json"; done | jq -s --argjson n "$shards" '{
        one: (map({shards, part, parts, total, critical, sampled}) | unique | length == 1),
        all: ((map(.shard) | sort == [range($n)]) and .[0].shards == $n),
        complete: (([.[].mutants[].name] | length) as $l | ($l == ([.[].mutants[].name] | unique | length)) and $l == .[0].critical + .[0].sampled),
        part: .[0].part, parts: .[0].parts, total: .[0].total}') || refuse "a plan.json is unreadable"
    jq -e '.one and .all and .complete' <<<"$plans" >/dev/null || refuse "the shards are not one run's: their plans do not add up"
    part=$(jq .part <<<"$plans") parts=$(jq .parts <<<"$plans") total=$(jq .total <<<"$plans")
fi
[[ ${#files[@]} -gt 0 ]] || { echo "mutants-report: no outcomes.json found (looked in: ${dirs[*]:-nothing})" >&2; exit 1; }

# One record per mutant: name, file, summary, and the diff path made absolute against its own output dir.
merged=$out/report-outcomes.json
for f in "${files[@]}"; do
    dir=$(cd "$(dirname "$f")" && pwd)
    plan=$dir/plan.json
    ((shards)) || plan=/dev/null
    # With a plan only what it names: a "delete field" mutant may run in two shards.
    jq --arg dir "$dir" --slurpfile plan "$plan" '($plan[0].mutants // [] | map({(.name): .critical}) | add // {}) as $planned
        | [.outcomes[]
        | select(.scenario | type == "object")
        | select(($plan | length == 0) or (.scenario.Mutant.name | in($planned)))
        | {name: .scenario.Mutant.name, file: .scenario.Mutant.file, summary: .summary, critical: $planned[.scenario.Mutant.name],
           diff: (if .diff_path then ($dir + "/" + .diff_path) else null end)}]' "$f"
done | jq -s 'add // []' >"$merged"

count() { jq --arg s "$1" '[.[] | select(.summary == $s)] | length' "$merged"; }
caught=$(count CaughtMutant)
timeout=$(count Timeout)
missed=$(count MissedMutant)
unviable=$(count Unviable)
good=$((caught + timeout))
judged=$((good + missed))

# group CRITICAL: "good judged" of the critical modules (true) or of the others (false).
group() { jq -r --argjson c "$1" '[.[] | select(.critical == $c)] | [([.[] | select(.summary == "CaughtMutant" or .summary == "Timeout")] | length),
    ([.[] | select(.summary != "Unviable")] | length)] | "\(.[0]) \(.[1])"' "$merged"; }
percent() { awk -v g="$1" -v j="$2" 'BEGIN { printf "%.1f %%", 100 * g / j }'; }
groups=""
if ((shards)); then
    read -r cgood cjudged < <(group true)
    read -r ogood ojudged < <(group false)
    ((judged)) || refuse "no mutant was judged over the whole tree"
    ((cjudged)) || refuse "no mutant of the critical modules was judged"
    ((ojudged)) || refuse "no mutant of the other modules was judged"
    ratio=$(percent $((cgood + parts * ogood)) $((cjudged + parts * ojudged)))
    pass=1
    ((100 * cgood >= MIN_PERCENT * cjudged)) || pass=0
    # good/judged >= m + 3 * sqrt(m * (1 - m) / judged) in integers, m = MIN_PERCENT / 100; a whole tree needs no margin.
    above=$((100 * ogood - MIN_PERCENT * ojudged))
    ((above >= 0 && (parts == 1 || above * above >= 9 * MIN_PERCENT * (100 - MIN_PERCENT) * ojudged))) || pass=0
    needs=$(awk -v m="$MIN_PERCENT" -v n="$ojudged" -v p="$parts" 'BEGIN { printf "%.1f %%", p == 1 ? m : m + 3 * sqrt(m * (100 - m) / n) }')
    groups="| Of $total mutants in all | caught | judged | ratio | needs |
|---|---:|---:|---:|---:|
| critical modules, every mutant | $cgood | $cjudged | $(percent "$cgood" "$cjudged") | $MIN_PERCENT.0 % |
| the others, part $((part + 1)) of $parts | $ogood | $ojudged | $(percent "$ogood" "$ojudged") | $needs |"
elif [[ $judged -eq 0 ]]; then
    ratio="n/a"
    pass=1
else
    ratio=$(percent "$good" "$judged")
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
    [[ -z $groups ]] || printf '%s\n\n' "$groups"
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
