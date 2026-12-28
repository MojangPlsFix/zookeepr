#!/usr/bin/env bash
# AC-BUILD-25 "Weekly shape": ci-lint rule `mutants-weekly-shape` passes on mutants-weekly.yml and names each
# deliberate break of it (a scratch copy of ci/, .github/ and the justfile is linted, never the real tree).
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_weekly_lint: FAIL: $*" >&2; fail=1; }

scratch=$work/tree
mkdir -p "$scratch"
cp -r "$root/ci" "$root/.github" "$root/justfile" "$scratch/"
[[ -d $root/.config ]] && cp -r "$root/.config" "$scratch/"
wf=$scratch/.github/workflows/mutants-weekly.yml
orig=$work/orig.yml
cp "$wf" "$orig"

lint() { (cd "$scratch" && python3 ci/ci-lint.py 2>&1) || true; }

# break NAME PATTERN PYTHON_REWRITE : rewrites the workflow text `s`, expects the lint to print PATTERN
break_it() {
    local name=$1 pat=$2 py=$3 out
    cp "$orig" "$wf"
    python3 - "$wf" "$py" <<'P'
import sys
p, code = sys.argv[1], sys.argv[2]
s = open(p).read()
before = s
exec(code)
assert s != before, "the rewrite changed nothing"
open(p, "w").write(s)
P
    out=$(lint)
    grep -qE "(mutants-weekly-shape|scheduled-run|concurrency): .*$pat" <<<"$out" || check "$name: lint output lacks /$pat/: $out"
}

out=$(lint)
grep -qE 'mutants-weekly-shape|scheduled-run|concurrency' <<<"$out" && check "the real workflow fails: $out"

break_it "push trigger" "triggers must be exactly" 's = s.replace("on:\n", "on:\n  push:\n    branches: [main]\n", 1)'
break_it "no schedule" "triggers must be exactly" 's = s.replace("  schedule:\n    - cron: \"7 7 * * 6\"\n", "")'
break_it "denominator" "shard must run exactly" 's = s.replace("}}/14", "}}/13")'
break_it "arguments differ" "shard must run exactly" 's = s.replace(" --part \"$PART\"", "")'
break_it "a part of its own" "PART from the one output" 's = s.replace("PART: ${{ needs.plan.outputs.part }}", "PART: 0/3")'
break_it "matrix gap" "matrix .k. must be 0..N-1" 's = s.replace("k: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]", "k: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13]")'
break_it "fail-fast" "fail-fast: false" 's = s.replace("fail-fast: false", "fail-fast: true")'
break_it "upload name" "shard must upload" 's = s.replace("name: mutants-shard-${{ matrix.k }}", "name: shard-${{ matrix.k }}")'
break_it "shard upload only on success" "needs .if: always" 's = s.replace("      - name: upload mutants.out\n        if: always()\n", "      - name: upload mutants.out\n", 1)'
break_it "report needs" "report must need .shard." 's = s.replace("    needs: [plan, shard]\n", "    needs: plan\n", 1)'
break_it "report if" "report needs .if: always" 's = s.replace("always() && needs.plan.outputs.run", "needs.plan.outputs.run", 1)'
break_it "report script" "report must run ci/mutants-report.sh" 's = s.replace("ci/mutants-report.sh", "echo")'
break_it "summary" "append report.md" 's = s.replace("report/report.md >>\"$GITHUB_STEP_SUMMARY\"", "report/report.md")'
break_it "shard result" "needs.shard.result" 's = s.replace("needs.shard.result", "needs.shard.outputs")'
break_it "download pattern" "pattern: mutants-shard" 's = s.replace("pattern: mutants-shard-*", "name: x")'
break_it "report upload" "upload .mutants-report" 's = s.replace("name: mutants-report\n          path: report", "name: other\n          path: report")'
break_it "canary" "must run .just mutants-canary" 's = s.replace("run: just mutants-canary", "run: echo")'
break_it "runner" "must run on ubuntu-24.04" 'a, b = s.split("  report:\n", 1); s = a + "  report:\n" + b.replace("runs-on: ubuntu-24.04", "runs-on: ubuntu-latest", 1)'
break_it "tests a green commit again" "job .plan. must run" 's = s.replace("run: ci/scheduled-run.sh", "run: true || ci/scheduled-run.sh", 1)'
break_it "a job that ignores the plan" "job .mutants-canary. must need .plan." 's = s.replace("  mutants-canary:\n    needs: plan\n", "  mutants-canary:\n", 1)'
break_it "every runner at once" "max-parallel" 's = s.replace("&& 6 ||", "&& 16 ||", 1)'
break_it "cancels the run in progress" "cancel-in-progress" 's = s.replace("cancel-in-progress: ${{ github.event_name != \"schedule\" }}".replace(chr(34), chr(39)), "cancel-in-progress: true", 1)'

[[ $fail -eq 0 ]] && echo "mutants_weekly_lint: ok"
exit "$fail"
