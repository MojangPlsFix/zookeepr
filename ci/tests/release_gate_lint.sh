#!/usr/bin/env bash
# ci-lint rules `e2e-gate` and `release-mutation-gate` (ROADMAP M5.B6, M5.X6) and the publish checks of `release-shape`
# (M5.B7): they pass on release.yml and name each deliberate break of the two gate jobs and of `publish` (a scratch copy
# of ci/, .github/ and the justfile is linted, never the real tree).
# shellcheck disable=SC2016 # the rewrites are Python source in single quotes
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "release_gate_lint: FAIL: $*" >&2; fail=1; }

scratch=$work/tree
mkdir -p "$scratch"
cp -r "$root/ci" "$root/.github" "$root/justfile" "$scratch/"
[[ -d $root/.config ]] && cp -r "$root/.config" "$scratch/"
lint() { (cd "$scratch" && python3 ci/ci-lint.py 2>&1) || true; }

# break_it FILE RULE NAME PATTERN PYTHON_REWRITE: rewrites FILE's text `s`, expects `<RULE>: …PATTERN` in the output
break_it() {
    local file=$scratch/$1 rule=$2 name=$3 pat=$4 py=$5 out
    cp "$file" "$work/orig"
    python3 - "$file" "$py" <<'P'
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
    cp "$work/orig" "$file"
}

out=$(lint)
grep -qE 'e2e-gate:|release-mutation-gate:|release-shape:' <<<"$out" && check "the real workflow fails: $out"

wf=.github/workflows/release.yml
rule=e2e-gate
break_it $wf $rule "no gate" 'job .e2e-gate. is missing' 's = s.replace("  e2e-gate:\n", "  e2e-gat:\n", 1)'
break_it $wf $rule "gate can be skipped" 'must always run' 's = s.replace("  e2e-gate:\n    needs: version\n", "  e2e-gate:\n    needs: version\n    if: github.ref_type == \x27tag\x27\n", 1)'
break_it $wf $rule "no dispatch permission" 'actions: write' 's = s.replace("      actions: write\n", "      actions: read\n", 1)'
break_it $wf $rule "prerelease not passed" 'take PRERELEASE' 's = s.replace("      PRERELEASE: ${{ needs.version.outputs.prerelease }}\n    steps:\n      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1\n      - name: gate-selftest", "      PRERELEASE: true\n    steps:\n      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1\n      - name: gate-selftest", 1)'
break_it $wf $rule "wrong commit" 'ci/release-gate.py e2e --sha' 's = s.replace("e2e --sha \"$GITHUB_SHA\"", "e2e --sha main", 1)'
break_it $wf $rule "no selftest" 'release-gate.py --selftest' 's = s.replace("        run: python3 ci/release-gate.py --selftest\n", "        run: true\n", 1)'
break_it $wf $rule "no artifact" 'upload the .e2e-gate. artifact' 's = s.replace("          name: e2e-gate\n          path: |", "          name: gate\n          path: |", 1)'
break_it $wf $rule "publish ignores the report" 'append gate/notes-e2e.md' 's = s.replace("          cat gate/notes-e2e.md >>notes.md\n", "", 1)'
break_it $wf $rule "report becomes an asset" 'exactly five assets' 's = s.replace("          name: e2e-gate\n          path: gate\n", "          name: e2e-gate\n          path: release-assets\n", 1)'
break_it $wf release-shape "publish skips the gate" 'must need every other job' 's = s.replace("windows, e2e-gate, mutation-gate]", "windows, mutation-gate]", 1)'
break_it $wf release-shape "packages land in a repository folder" 'does not exist in the repository' 's = s.replace("          name: release-linux\n          path: release-assets\n", "          name: release-linux\n          path: ci\n", 1)'
break_it $wf release-shape "an alpha marked prerelease" 'never .--prerelease.' 's = s.replace("--verify-tag --latest", "--verify-tag --latest --prerelease", 1)'
break_it $wf release-shape "the one-line install unsmoked" 'one-line-install' 's = s.replace("      - name: one-line-install\n", "      - name: one-line\n", 1)'
break_it $wf release-shape "sizes unchecked on Linux" "binary-size.* step running ci/size-check.py on both" 's = s.replace("target/x86_64-unknown-linux-musl/release/zookeepr target/release/zookeepr-app\n      - name: tarball", "target/release/zookeepr-app\n      - name: tarball", 1)'
break_it ci/release-gate.py $rule "wsl dropped from the requirements" 'REQUIRED_E2E must be' 's = s.replace("\"e2e-windows-full\", \"e2e-wsl\", ", "\"e2e-windows-full\", ", 1)'
break_it ci/release-gate.py $rule "a nightly int job dropped" 'REQUIRED_E2E must be' 's = s.replace("\"offline-guard\", ", "", 1)'
break_it ci/release-gate.py $rule "a waiver" 'no e2e group may be waived' 's = s.replace("WSL2_NOTES = ", "WAIVABLE_E2E = \"e2e-wsl\"\nWSL2_NOTES = ", 1)'
break_it ci/release-gate.py $rule "no WSL2 record" 'WSL2_NOTES' 's = s.replace("WSL2_NOTES = \"refs/notes/e2e-wsl2\"", "WSL2_NOTES = \"refs/notes/other\"", 1)'
break_it .github/workflows/e2e-nightly.yml $rule "nightly lost a required job" 'does not define .e2e-windows-full.' 's = s.replace("\n  e2e-windows-full:\n", "\n  e2e-windows-ful:\n", 1)'
break_it .github/workflows/e2e-nightly.yml $rule "nightly lost a required int job" 'does not define .shell-matrix.' 's = s.replace("\n  shell-matrix:\n", "\n  shells:\n", 1)'

rule=release-mutation-gate
break_it $wf $rule "no gate" 'job .mutation-gate. is missing' 's = s.replace("  mutation-gate:\n", "  mutation-gat:\n", 1)'
break_it $wf $rule "gate can be skipped" 'must always run' 's = s.replace("  mutation-gate:\n    needs: version\n", "  mutation-gate:\n    needs: version\n    if: github.ref_type == \x27tag\x27\n", 1)'
break_it $wf $rule "no dispatch permission" 'actions: write' 's = s.replace("      actions: write\n", "      actions: read\n", 2)'
break_it $wf $rule "skips unchecked" 'ci/check-mutants-skips.sh' 's = s.replace("        run: ci/check-mutants-skips.sh\n", "        run: true\n", 1)'
break_it $wf $rule "no report script" 'ci/mutants-report.sh' 's = s.replace("          ci/mutants-report.sh --full-tree 16 \"${dirs[@]}\"\n", "          true\n", 1)'
break_it $wf $rule "n/a passes" 'must judge the whole tree' 's = s.replace("ci/mutants-report.sh --full-tree 16 ", "ci/mutants-report.sh ", 1)'
break_it $wf $rule "a shard count of its own" 'must judge the whole tree' 's = s.replace("ci/mutants-report.sh --full-tree 16 ", "ci/mutants-report.sh --full-tree 15 ", 1)'
break_it $wf $rule "own threshold" 'must not state the threshold' 's = s.replace("          dirs=(gate/shards/mutants-shard-*)\n", "          dirs=(gate/shards/mutants-shard-*)\n          echo 90\n", 1)'

if ((fail)); then exit 1; fi
echo "release_gate_lint: ok"
