#!/usr/bin/env bash
# ci-lint rules `changes-gate` and `cache-key` (DECISIONS 2026-12-25 "Development speed"): they pass on ci.yml and name
# each deliberate break of what lets a partial run pass for a full one (a scratch copy of ci/, .github/ and the justfile
# is linted, never the real tree).
# shellcheck disable=SC2016 # the rewrites are Python source in single quotes
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "changes_gate_lint: FAIL: $*" >&2; fail=1; }

scratch=$work/tree
mkdir -p "$scratch"
cp -r "$root/ci" "$root/.github" "$root/justfile" "$root/.config" "$scratch/"
wf=$scratch/.github/workflows/ci.yml
orig=$work/orig.yml
cp "$wf" "$orig"
lint() { (cd "$scratch" && python3 ci/ci-lint.py 2>&1) || true; }

# break_it NAME RULE PATTERN PYTHON_REWRITE: rewrites the workflow text `s`, expects `RULE: …PATTERN` in the output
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
grep -qE 'changes-gate|cache-key' <<<"$out" && check "the real ci.yml fails: $out"

G=changes-gate
break_it "a draft's check satisfies the ruleset" $G 'must be called' 's = s.replace("&& \x27ci-draft\x27 || \x27ci-passed\x27", "&& \x27ci-passed\x27 || \x27ci-passed\x27")'
break_it "a dispatch satisfies the ruleset" $G 'must be called' 's = s.replace("github.event_name == \x27workflow_dispatch\x27 && \x27ci-dispatch\x27 || ", "")'
break_it "ready for review runs nothing" $G 'ready_for_review' 's = s.replace(", ready_for_review]", "]")'
break_it "the draft state ignored" $G 'take DRAFT' 's = s.replace("github.event.pull_request.draft }}\n        run", "true }}\n        run")'
break_it "a gate of its own" $G 'smoke-2204. must be gated with exactly' 's = s.replace("  smoke-2204:\n    needs: [changes, release-linux, musl-linux]\n    if: needs.changes.outputs.full", "  smoke-2204:\n    needs: [changes, release-linux, musl-linux]\n    if: needs.changes.outputs.ui")'
break_it "a job always skippable" $G 'GATES must be the pairs' 's = s.replace("            linux=code lint-linux=code", "            deny=full linux=code lint-linux=code")'
break_it "another verdict" $G 'judge .toJSON' 's = s.replace("        run: ci/ci-passed.sh\n", "        run: true\n")'
break_it "an undeclared gate" $G 'not in JOB_GATES' 's = s.replace("  deny:\n", "  deny:\n    if: needs.changes.outputs.full == \x27true\x27\n", 1)'
break_it "an output lost" $G 'export .full.' 's = s.replace("      full: ${{ steps.changes.outputs.full }}\n", "")'
break_it "the selection lost" e2e-pr-shape 'test-int "\$INT"' 's = s.replace(" test-int \"$INT\"", " test-int")'
break_it "rust-cache used directly" cache-key 'use ./.github/actions/rust-cache' 's = s.replace("uses: ./.github/actions/rust-cache", "uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0", 1)'

if ((fail)); then exit 1; fi
echo "changes_gate_lint: ok"
