#!/usr/bin/env bash
# ci-lint rule `mutants-pr-shape` (AC-BUILD-22): passes on ci.yml and names each deliberate break of the sharded PR gate
# (a scratch copy of ci/, .github/ and the justfile is linted, never the real tree).
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_pr_lint: FAIL: $*" >&2; fail=1; }

scratch=$work/tree
mkdir -p "$scratch"
cp -r "$root/ci" "$root/.github" "$root/justfile" "$scratch/"
[[ -d $root/.config ]] && cp -r "$root/.config" "$scratch/"
wf=$scratch/.github/workflows/ci.yml
orig=$work/orig.yml
cp "$wf" "$orig"

lint() { (cd "$scratch" && python3 ci/ci-lint.py 2>&1) || true; }

# break_it NAME RULE PATTERN PYTHON_REWRITE: rewrites the workflow text `s`, expects the lint to print `RULE: ...PATTERN`
break_it() {
    local name=$1 rule=$2 pat=$3 py=$4 out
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
    grep -qE "$rule: .*$pat" <<<"$out" || check "$name: lint output lacks /$rule: .*$pat/: $out"
}

out=$(lint)
grep -qE 'mutants-pr-shape|ci-passed' <<<"$out" && check "the real ci.yml fails: $out"

S=mutants-pr-shape
break_it "gate dropped from ci-passed" ci-passed "mutants-pr. is not in .ci-passed.needs" 's = s.replace("mutants-pr-shard, mutants-pr]", "mutants-pr-shard]")'
break_it "shard dropped from ci-passed" ci-passed "mutants-pr-shard. is not in" 's = s.replace("mutants-pr-plan, mutants-pr-shard, mutants-pr]", "mutants-pr-plan, mutants-pr]")'
break_it "denominator" $S "mutants-pr-shard must run" 's = s.replace("\"${{ matrix.k }}/$SHARDS\"", "\"${{ matrix.k }}/4\"")'
break_it "shuffle" $S "mutants-pr-shard must run" 's = s.replace(" --sharding round-robin --no-shuffle\n      - name: upload mutants.out\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: mutants-pr-shard", "\n      - name: upload mutants.out\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: mutants-pr-shard")'
break_it "fail-fast" $S "fail-fast: false" 's = s.replace("      fail-fast: false\n      matrix:\n        k: ${{ fromJSON(needs.mutants-pr-plan", "      fail-fast: true\n      matrix:\n        k: ${{ fromJSON(needs.mutants-pr-plan")'
break_it "static matrix" $S "matrix .k. must be" 's = s.replace("k: ${{ fromJSON(needs.mutants-pr-plan.outputs.matrix) }}", "k: [0, 1, 2, 3]")'
break_it "moving base" $S "must diff against" 's = s.replace("ci/mutants-critical-diff.sh \"$BASE\"...HEAD", "ci/mutants-critical-diff.sh origin/main...")'
break_it "every module" $S "must diff against" 's = s.replace("ci/mutants-critical-diff.sh \"$BASE\"...HEAD", "git diff \"$BASE\"...HEAD")'
break_it "plan script" $S "must run ci/mutants-pr-plan.sh" 's = s.replace("run: ci/mutants-pr-plan.sh mutants-pr.diff", "run: echo")'
break_it "diff artifact" $S "upload the diff as" 's = s.replace("name: mutants-pr-diff\n          path: mutants-pr.diff", "name: other\n          path: mutants-pr.diff")'
break_it "shard artifact condition" $S "must upload .mutants-pr-shard" 's = s.replace("      - name: upload mutants.out\n        if: always()\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: mutants-pr-shard", "      - name: upload mutants.out\n        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: mutants-pr-shard")'
break_it "shard timeout" $S "timeout-minutes must be at most 60" 's = s.replace("  mutants-pr-shard:\n    needs: [changes, mutants-pr-plan]\n    if: needs.changes.outputs.mutants == \x27true\x27\n    runs-on: ubuntu-24.04\n    timeout-minutes: 60", "  mutants-pr-shard:\n    needs: [changes, mutants-pr-plan]\n    if: needs.changes.outputs.mutants == \x27true\x27\n    runs-on: ubuntu-24.04\n    timeout-minutes: 120")'
break_it "gate if" $S "mutants-pr needs .if: always" 's = s.replace("if: always() && needs.changes.outputs.mutants", "if: needs.changes.outputs.mutants")'
break_it "gate needs" $S "gate\\) must need mutants-pr-shard" 's = s.replace("needs: [changes, mutants-pr-checks, mutants-pr-plan, mutants-pr-shard]", "needs: [changes, mutants-pr-checks, mutants-pr-plan]")'
break_it "gate merge" $S "mutants-pr must run ci/mutants-pr-merge.sh" 's = s.replace("ci/mutants-pr-merge.sh \"${dirs[@]}\"", "true")'
break_it "gate results" $S "result is not success" 's = s.replace("if [[ $result != success ]]; then echo \"mutants-pr:", "if [[ $result == nothing ]]; then echo \"mutants-pr:")'
break_it "gate pattern" $S "pattern: mutants-pr-shard" 's = s.replace("pattern: mutants-pr-shard-*", "pattern: other-*")'
break_it "checks" $S "mutants-pr-checks must run .just mutants-scope-check" 's = s.replace("mutants-skips-check mutants-scope-check mutants-filter-check", "mutants-skips-check mutants-filter-check")'
break_it "fetch depth" $S "mutants-pr-shard must check out with fetch-depth" 's = s.replace("  mutants-pr-shard:", "  mutants-pr-shard-x:", 1).replace("mutants-pr-shard-x:", "mutants-pr-shard:", 1); i = s.index("  mutants-pr-shard:"); j = s.index("fetch-depth: 0", i); s = s[:j] + "fetch-depth: 1" + s[j + len("fetch-depth: 0"):]'

[[ $fail -eq 0 ]] && echo "mutants_pr_lint: ok"
exit "$fail"
