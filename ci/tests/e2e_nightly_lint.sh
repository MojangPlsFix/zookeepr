#!/usr/bin/env bash
# ci-lint rules `e2e-nightly-shape` and `test-weekly-shape` (ROADMAP M2.B1): they pass on the real workflows and name each
# deliberate break of them (a scratch copy of ci/, .github/ and the justfile is linted, never the real tree). Also rule
# `test-caps` (testing/E2E.md §2.7) over the same workflows and a test file that needs `pwsh`, and the rules
# `test-hooks-kept` over macos-spike.yml and `no-issues`.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "e2e_nightly_lint: FAIL: $*" >&2; fail=1; }

scratch=$work/tree
mkdir -p "$scratch"
cp -r "$root/ci" "$root/.github" "$root/justfile" "$scratch/"
[[ -d $root/.config ]] && cp -r "$root/.config" "$scratch/"
mkdir -p "$scratch/crates/x/tests"
printf '#[test]\nfn t() {\n    return zookeepr_testkit::skip_without("pwsh", "none");\n}\n' >"$scratch/crates/x/tests/pwsh.rs"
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
grep -qE 'e2e-nightly-shape|test-weekly-shape|test-caps' <<<"$out" && check "the real workflows fail: $out"

wf=.github/workflows/e2e-nightly.yml
rule=e2e-nightly-shape
break_it $wf $rule "push trigger" 'triggers must be exactly' 's = s.replace("on:\n", "on:\n  push:\n", 1)'
break_it $wf $rule "three int shards" 'shard: \[1, 2, 3, 4\]' 's = s.replace("shard: [1, 2, 3, 4]", "shard: [1, 2, 3]", 1)'
break_it $wf $rule "pr scale" 'ZOOKEEPR_TEST_SCALE=nightly' 's = s.replace("ZOOKEEPR_TEST_SCALE: nightly", "ZOOKEEPR_TEST_SCALE: pr", 1)'
break_it $wf $rule "fast tier e2e" 'e2e-linux-full must run' 's = s.replace("e2e --tier full --partition", "e2e --tier fast --partition", 1)'
break_it $wf $rule "four seeds" 'seed: \[1, 2, 3, 4, 5\]' 's = s.replace("seed: [1, 2, 3, 4, 5]", "seed: [1, 2, 3, 4]")'
break_it $wf $rule "no linger" 'enable-linger' 's = s.replace("sudo loginctl enable-linger", "sudo loginctl show-user")'
break_it $wf $rule "git pin missing" 'git-matrix matrix' 's = s.replace("git: [2.31.8, 2.36.6, distro, latest]", "git: [2.36.6, distro, latest]")'
break_it $wf $rule "unpinned git built" 'git-build matrix' 's = s.replace("git: [2.31.8, 2.36.6, latest]", "git: [2.31.8, 2.36.6, 2.40.0]")'
break_it $wf $rule "no shell set" 'shell-matrix needs' 's = s.replace("set: [linux-distro, linux-latest, windows]", "set: [linux-distro, windows]")'
break_it $wf $rule "no quarantined step" 'flake-hunt must run its quarantined' 's = s.replace("--quarantined flake-hunt-", "flake-hunt-q-")'
break_it $wf $rule "junit retention" 'systemd-linux must upload `junit' 's = s.replace("name: junit-systemd-linux\n          path: junit\n          retention-days: 30", "name: junit-systemd-linux\n          path: junit\n          retention-days: 7")'
break_it $wf $rule "report misses a job" 'missing \[.offline-guard.\]' 's = s.replace("systemd-linux, offline-guard, git-build", "systemd-linux, git-build")'
break_it $wf no-issues "a job that files issues" 'at jobs/report' 's = s.replace("  report:\n", "  report:\n    permissions:\n      issues: write\n", 1).replace("    timeout-minutes: 15\n    permissions:\n      contents: read\n", "    timeout-minutes: 15\n", 1)'
break_it $wf no-issues "every permission" 'at top level' 's = s.replace("permissions:\n  contents: read\n", "permissions: write-all\n", 1)'
break_it $wf $rule "report retention" 'e2e-report. under' 's = s.replace("retention-days: 90", "retention-days: 30")'
break_it $wf $rule "no junit profile" 'NEXTEST_PROFILE' 's = s.replace("NEXTEST_PROFILE: ci", "NEXTEST_PROFILE: default")'
break_it $wf $rule "wsl2 in CI" 'import WSL1 distros' 's = s.replace("-Version 1 -Variant", "-Version 2 -Variant")'
break_it $wf $rule "wsl2 tests in CI" 'never --wsl2' 's = s.replace("ci/nightly-run.sh e2e-wsl e2e-wsl\n", "ci/nightly-run.sh e2e-wsl e2e-wsl --wsl2\n", 1)'
break_it $wf $rule "no musl bins" 'just e2e-build-wsl' 's = s.replace("          just e2e-build-wsl\n", "", 1)'
break_it ci/images/git/Dockerfile $rule "pin dropped from the image" 'git-build matrix' 's = s.replace("    2.31.8) sha=", "    2.31.7) sha=")'

wf=.github/workflows/test-weekly.yml
rule=test-weekly-shape
break_it $wf $rule "no flake-review" 'flake-review. is missing' 's = s.replace("  flake-review:", "  review:")'
break_it $wf $rule "report retention" 'flake-report' 's = s.replace("retention-days: 90", "retention-days: 5")'
break_it $wf $rule "sizes unmeasured" 'binary-size. must run' 's = s.replace("run: just size-check", "run: true")'
break_it $wf $rule "sizes of another profile" 'release profile as it is' 's = s.replace("env:\n", "env:\n  CARGO_PROFILE_RELEASE_LTO: thin\n", 1)'

wf=.github/workflows/e2e-nightly.yml
rule=test-caps
break_it $wf $rule "job declares nothing" 'job .int-linux-full. runs tests without' 's = s.replace("      ZOOKEEPR_TEST_CAPS: unprivileged,dbus,sshd,zsh,fish,xvfb,weston,previous-release\n      ZOOKEEPR_TEST_SCALE", "      ZOOKEEPR_TEST_SCALE", 1)'
break_it $wf $rule "a typo" 'unknown capability .fihs.' 's = s.replace("caps: unprivileged,zsh,fish\n", "caps: unprivileged,zsh,fihs\n", 1)'
break_it $wf $rule "a test that runs nowhere" 'no CI job declares .pwsh.' 's = s.replace("zsh,fish,pwsh\n", "zsh,fish\n", 1)'
break_it crates/x/tests/pwsh.rs $rule "wrong OS" 'no CI job on windows declares .pwsh.' 's = "#![cfg(windows)]\n" + s'
break_it crates/x/tests/pwsh.rs $rule "unchecked name" 'as a string literal' 's = s.replace("\"pwsh\"", "NAME")'

break_it .github/workflows/macos-spike.yml test-hooks-kept "a test run without the hooks" 'pty_smoke' 's = s.replace("--features test-hooks --test pty_smoke", "--test pty_smoke", 1)'

rm "$scratch/.github/workflows/e2e-nightly.yml"
grep -q 'e2e-nightly-shape: .github/workflows/e2e-nightly.yml does not exist' <<<"$(lint)" || check "a missing workflow passes"

if ((fail)); then exit 1; fi
echo "e2e_nightly_lint: ok"
