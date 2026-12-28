#!/usr/bin/env bash
# AC-BUILD-25: ci/mutants-report.sh on canned outcomes: the ratio, the 90 % rule, the merge of shards, the outputs, and
# the refusals of `--full-tree` (the release and nightly judge).
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
fx=$root/ci/mutants-fixtures/outcomes
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_report: FAIL: $*" >&2; fail=1; }
n=0

# mk NAME CAUGHT TIMEOUT MISSED UNVIABLE [FILE] -> $work/NAME/mutants.out/outcomes.json
mk() {
    local d=$work/$1/mutants.out
    mkdir -p "$d"
    jq -n --argjson c "$2" --argjson t "$3" --argjson m "$4" --argjson u "$5" --arg f "${6:-crates/zookeepr-proto/src/codec.rs}" '
      def mut($n; $s): {scenario: {Mutant: {name: $n, file: $f}}, summary: $s, diff_path: "diff/\($n).diff"};
      {outcomes: ([{scenario: "Baseline", summary: "Success"}]
        + [range(0;$c) | mut("caught \(.)"; "CaughtMutant")] + [range(0;$t) | mut("timeout \(.)"; "Timeout")]
        + [range(0;$m) | mut("missed \(.)"; "MissedMutant")] + [range(0;$u) | mut("unviable \(.)"; "Unviable")])}' >"$d/outcomes.json"
}

# judge NAME WANT_RC WANT_RATIO DIR...
judge() {
    local name=$1 want=$2 ratio=$3 rc
    shift 3
    n=$((n + 1))
    set +e
    REPORT_DIR=$work/out$n "$root/ci/mutants-report.sh" "$@" >"$work/log$n" 2>&1
    rc=$?
    set -e
    [[ $rc -eq $want ]] || check "$name: exit $rc, expected $want ($(cat "$work/log$n"))"
    grep -q "ratio $ratio (" "$work/out$n/report.md" || check "$name: report.md lacks 'ratio $ratio': $(head -3 "$work/out$n/report.md")"
    grep -q "ratio $ratio (" "$work/out$n/report.html" || check "$name: report.html lacks 'ratio $ratio'"
}

mk a 90 0 10 0;   judge "90 caught + 10 missed" 0 "90.0 %" "$work/a"
mk b 89 0 11 0;   judge "89 caught + 11 missed" 1 "89.0 %" "$work/b"
mk c 80 10 10 0;  judge "80 caught + 10 timeout + 10 missed" 0 "90.0 %" "$work/c"
mk d 88 1 11 0;   judge "88 caught + 1 timeout + 11 missed" 1 "89.0 %" "$work/d"
mk e 90 0 10 500; judge "adding 500 unviable (pass)" 0 "90.0 %" "$work/e"
mk f 89 0 11 500; judge "adding 500 unviable (fail)" 1 "89.0 %" "$work/f"
mk g1 50 0 0 0 crates/zookeepr-proto/src/a.rs
mk g2 39 0 11 0 crates/zookeepr-proto/src/b.rs
judge "shards 50/0 + 39/11" 1 "89.0 %" "$work/g1" "$work/g2"
mk h 0 0 0 0;     judge "zero mutants" 0 "n/a" "$work/h"
mk i 0 0 0 7;     judge "unviable only" 0 "n/a" "$work/i"
# 1 missed of 3 is 66.7 %: the one-decimal ratio is shown, the integer rule decides (not the rounded text).
mk j 2 0 1 0;     judge "2 caught + 1 missed" 1 "66.7 %" "$work/j"
# 899 / 1000 is 89.9 %, which prints as 89.9 and fails; 900 / 1000 passes.
mk k 899 0 101 0; judge "899 of 1000" 1 "89.9 %" "$work/k"
mk l 900 0 100 0; judge "900 of 1000" 0 "90.0 %" "$work/l"

# The canned fixture files, passed as shard directories (a directory that contains outcomes.json).
for f in caught-only caught-timeout timeout-missed unviable-only; do
    mkdir -p "$work/fx-$f"
    cp "$fx/$f.json" "$work/fx-$f/outcomes.json"
done
judge "fixture caught-only" 0 "100.0 %" "$work/fx-caught-only"
judge "fixture caught-timeout" 0 "100.0 %" "$work/fx-caught-timeout"
judge "fixture timeout-missed" 1 "66.7 %" "$work/fx-timeout-missed"
judge "fixture unviable-only" 0 "n/a" "$work/fx-unviable-only"

# Outputs: totals, per-file rows, every missed mutant with its diff file, the skips section.
mk m1 3 1 0 2 crates/zookeepr-proto/src/a.rs
mk m2 1 0 2 0 crates/zookeepr/src/core/b.rs
judge "outputs" 1 "71.4 %" "$work/m1" "$work/m2"   # 5 good, 2 missed: 71.4 %
md=$work/out$n/report.md
html=$work/out$n/report.html
grep -qE '^\| caught \| 4 \|$' "$md" || check "md: caught total"
grep -qE '^\| timeout .*\| 1 \|$' "$md" || check "md: timeout total"
grep -qE '^\| missed \| 2 \|$' "$md" || check "md: missed total"
grep -qE '^\| unviable .*\| 2 \|$' "$md" || check "md: unviable total"
grep -qF '| `crates/zookeepr-proto/src/a.rs` | 3 | 1 | 0 | 2 |' "$md" || check "md: per-file row of a.rs"
grep -qF '| `crates/zookeepr/src/core/b.rs` | 1 | 0 | 2 | 0 |' "$md" || check "md: per-file row of b.rs"
grep -qF -- "- \`missed 0\` (diff: \`$work/m2/mutants.out/diff/missed 0.diff\`)" "$md" || check "md: missed mutant with its diff"
grep -q '^## Skips' "$md" || check "md: skips section"
grep -q '<h2>Skips</h2>' "$html" || check "html: skips section"
grep -qF 'crates/zookeepr/src/core/b.rs' "$html" || check "html: per-file row"
grep -qF 'missed 1' "$html" || check "html: missed mutants"
jq -e 'length == 9' "$work/out$n/report-outcomes.json" >/dev/null || check "merged outcomes do not hold 9 mutants"

# An artifact layout: a directory that contains mutants.out; nothing to read is an error.
mkdir -p "$work/empty"
if REPORT_DIR=$work/outx "$root/ci/mutants-report.sh" "$work/empty" >/dev/null 2>&1; then check "a directory without outcomes.json passed"; fi

# --full-tree: the release path. "Nothing" is not a pass there.
# refused NAME REASON ARGS...: exit 1, REASON on stderr and in report.md.
refused() {
    local name=$1 reason=$2 rc
    shift 2
    n=$((n + 1))
    set +e
    REPORT_DIR=$work/out$n "$root/ci/mutants-report.sh" "$@" >"$work/log$n" 2>&1
    rc=$?
    set -e
    [[ $rc -eq 1 ]] || check "$name: exit $rc, expected 1 ($(cat "$work/log$n"))"
    grep -q -- "$reason" "$work/log$n" || check "$name: output lacks '$reason': $(cat "$work/log$n")"
    grep -q -- "FAIL.*$reason" "$work/out$n/report.md" || check "$name: report.md lacks the refusal"
}
# shard NAME K N PART PARTS CRITICAL(caught missed) OTHERS(caught missed): $work/NAME with its plan; run_total CRITICAL OTHERS
# then writes the counts of the whole run into the plans of the shards named after it.
shard() {
    local d=$work/$1
    mkdir -p "$d"
    jq -n --arg n "$1" --argjson c "$6" --argjson cm "$7" --argjson o "$8" --argjson om "$9" '
      def mut($k; $s): {scenario: {Mutant: {name: "\($n) \($k)", file: "crates/x/src/\($k[0:1]).rs"}}, summary: $s};
      {outcomes: ([{scenario: "Baseline", summary: "Success"}]
        + [range(0;$c) | mut("c\(.)"; "CaughtMutant")] + [range(0;$cm) | mut("cm\(.)"; "MissedMutant")]
        + [range(0;$o) | mut("o\(.)"; "CaughtMutant")] + [range(0;$om) | mut("om\(.)"; "MissedMutant")])}' >"$d/outcomes.json"
    jq --argjson k "$2" --argjson n "$3" --argjson p "$4" --argjson m "$5" '{shard: $k, shards: $n, part: $p, parts: $m, total: 9000,
        mutants: [.outcomes[].scenario | objects | .Mutant.name | {name: ., critical: test(" c")}]}' "$d/outcomes.json" >"$d/plan.json"
}
run_total() {
    local d critical=$1 sampled=$2
    shift 2
    for d in "$@"; do
        jq --argjson c "$critical" --argjson s "$sampled" '. + {critical: $c, sampled: $s}' "$work/$d/plan.json" >"$work/tmp"
        mv "$work/tmp" "$work/$d/plan.json"
    done
}
# pair NAME C CM O OM [PARTS]: a run of two shards, all of the critical modules' mutants in the first.
pair() {
    shard "$1-0" 0 2 1 "${6:-3}" "$2" "$3" 0 0
    shard "$1-1" 1 2 1 "${6:-3}" 0 0 "$4" "$5"
    run_total $(($2 + $3)) $(($4 + $5)) "$1-0" "$1-1"
}
tree() { judge "$1" "$2" "$3" --full-tree 2 "$work/$4-0" "$work/$4-1"; }
pair ok 90 10 990 10;     tree "the whole tree's ratio counts the part three times" 0 "98.7 %" ok
grep -qF '| critical modules, every mutant | 90 | 100 | 90.0 % | 90.0 % |' "$work/out$n/report.md" || check "the row of the critical modules"
grep -qF '| the others, part 2 of 3 | 990 | 1000 | 99.0 % | 92.8 % |' "$work/out$n/report.md" || check "the row of the others"
pair crit 89 11 1000 0;   tree "critical modules below 90 % behind good others" 1 "99.6 %" crit
pair rest 1000 0 880 120; tree "others below 90 % behind good critical modules" 1 "91.0 %" rest
pair near 100 0 928 72;   tree "a part of 1000 just short of its margin" 1 "93.0 %" near
pair over 100 0 929 71;   tree "a part of 1000 just over it" 0 "93.1 %" over
pair full 100 0 900 100 1; tree "all parts at once need no margin" 0 "90.9 %" full
# A "delete field" mutant that the other shard has in its plan counts once.
jq '.outcomes += [{scenario: {Mutant: {name: "ok-1 om0", file: "x"}}, summary: "MissedMutant"}]' "$work/ok-0/outcomes.json" >"$work/tmp"
mv "$work/tmp" "$work/ok-0/outcomes.json"
tree "a mutant run twice" 0 "98.7 %" ok

full() { refused "$1" "$2" --full-tree 2 "$work/$3" "$work/$4"; }
refused "a shard missing" "1 of 2 shard results" --full-tree 2 "$work/ok-0"
broken() { rm -rf "${work:?}/$1" && cp -r "$work/ok-1" "$work/$1"; }
broken noresult; rm "$work/noresult/outcomes.json"
full "a shard without a result" "holds no outcomes.json" ok-0 noresult
broken garbage; printf '{"outcomes": [' >"$work/garbage/outcomes.json"
full "a truncated result" "is unreadable" ok-0 garbage
broken nooutcomes; printf '{}' >"$work/nooutcomes/outcomes.json"
full "a result without outcomes" "is unreadable" ok-0 nooutcomes
broken badbase; printf '{"outcomes":[{"scenario":"Baseline","summary":"Failure"}]}' >"$work/badbase/outcomes.json"
full "a failed baseline" "no successful baseline" ok-0 badbase
broken nobase; printf '{"outcomes":[]}' >"$work/nobase/outcomes.json"
full "no baseline" "no successful baseline" ok-0 nobase
broken noplan; rm "$work/noplan/plan.json"
full "a shard without its plan" "has no plan.json" ok-0 noplan
broken cutoff; jq '.outcomes |= .[:-5]' "$work/ok-1/outcomes.json" >"$work/cutoff/outcomes.json"
full "a shard that stopped early" "lacks 5 of the mutants it was given" ok-0 cutoff
broken other; jq '.part = 2' "$work/ok-1/plan.json" >"$work/other/plan.json"
full "shards of two weeks" "do not add up" ok-0 other
broken fewer; jq '.mutants |= .[:-1]' "$work/ok-1/plan.json" >"$work/fewer/plan.json"
full "a mutant in no plan" "do not add up" ok-0 fewer
full "the same shard twice" "do not add up" ok-0 ok-0
pair none 0 0 0 0;    full "nothing judged" "no mutant was judged" none-0 none-1
pair nocrit 0 0 50 0; full "nothing of the critical modules" "no mutant of the critical modules" nocrit-0 nocrit-1
pair noother 50 0 0 0; full "nothing of the others" "no mutant of the other modules" noother-0 noother-1

[[ $fail -eq 0 ]] && echo "mutants_report: ok"
exit "$fail"
