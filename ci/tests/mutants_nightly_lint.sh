#!/usr/bin/env bash
# AC-BUILD-25 "Nightly shape": ci-lint rule `mutants-nightly-shape` passes on mutants-nightly.yml and names each
# deliberate break of it (a scratch copy of ci/, .github/ and the justfile is linted, never the real tree).
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_nightly_lint: FAIL: $*" >&2; fail=1; }

scratch=$work/tree
mkdir -p "$scratch"
cp -r "$root/ci" "$root/.github" "$root/justfile" "$scratch/"
[[ -d $root/.config ]] && cp -r "$root/.config" "$scratch/"
wf=$scratch/.github/workflows/mutants-nightly.yml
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
    grep -qE "mutants-nightly-shape: .*$pat" <<<"$out" || check "$name: lint output lacks /$pat/: $out"
}

out=$(lint)
grep -q 'mutants-nightly-shape' <<<"$out" && check "the real workflow fails: $out"

break_it "push trigger" "triggers must be exactly" 's = s.replace("on:\n", "on:\n  push:\n    branches: [main]\n", 1)'
break_it "no schedule" "triggers must be exactly" 's = s.replace("  schedule:\n    - cron: \"37 2 * * *\"\n", "")'
break_it "denominator" "shard must run exactly" 's = s.replace("}}/16", "}}/15")'
break_it "arguments differ" "shard must run exactly" 's = s.replace(" --no-shuffle", "")'
break_it "matrix gap" "matrix .k. must be 0..N-1" 's = s.replace("k: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]", "k: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15]")'
break_it "fail-fast" "fail-fast: false" 's = s.replace("fail-fast: false", "fail-fast: true")'
break_it "upload name" "shard must upload" 's = s.replace("name: mutants-shard-${{ matrix.k }}", "name: shard-${{ matrix.k }}")'
break_it "shard upload only on success" "needs .if: always" 's = s.replace("      - name: upload mutants.out\n        if: always()\n", "      - name: upload mutants.out\n", 1)'
break_it "report needs" "report must need .shard." 's = s.replace("    needs: shard\n", "", 1)'
break_it "report if" "report needs .if: always" 's = s.replace("    needs: shard\n    if: always()\n", "    needs: shard\n", 1)'
break_it "report script" "report must run ci/mutants-report.sh" 's = s.replace("ci/mutants-report.sh", "echo")'
break_it "summary" "append report.md" 's = s.replace("report/report.md >>\"$GITHUB_STEP_SUMMARY\"", "report/report.md")'
break_it "shard result" "needs.shard.result" 's = s.replace("needs.shard.result", "needs.shard.outputs")'
break_it "download pattern" "pattern: mutants-shard" 's = s.replace("pattern: mutants-shard-*", "name: x")'
break_it "report upload" "upload .mutants-report" 's = s.replace("name: mutants-report\n          path: report", "name: other\n          path: report")'
break_it "canary" "must run .just mutants-canary" 's = s.replace("run: just mutants-canary", "run: echo")'
break_it "runner" "must run on ubuntu-24.04" 's = s.replace("  report:\n    needs: shard\n    if: always()\n    runs-on: ubuntu-24.04", "  report:\n    needs: shard\n    if: always()\n    runs-on: ubuntu-latest")'

[[ $fail -eq 0 ]] && echo "mutants_nightly_lint: ok"
exit "$fail"
