#!/usr/bin/env bash
# AC-BUILD-23: ci/mutants-gate.sh decides on cargo-mutants' exit code and outcomes.json; a stub `cargo mutants` replays
# the canned outcomes of ci/mutants-fixtures/outcomes/ with a chosen exit code.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
fx=$root/ci/mutants-fixtures/outcomes
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { echo "mutants_gate: FAIL: $*" >&2; fail=1; }

mkdir -p "$work/bin"
cat >"$work/bin/cargo" <<'S'
#!/usr/bin/env bash
# stub: `cargo mutants --output DIR …` writes $STUB_OUTCOMES (when set) to DIR/mutants.out and exits $STUB_RC
# `cargo mutants --list …` prints $STUB_LIST (default: one mutant) instead.
[[ ${0##*/} != cargo || $1 == mutants ]] || { echo "stub cargo: unexpected $*" >&2; exit 99; }
if [[ " $* " == *" --list --json "* ]]; then
    jq -nc '[range(40) | {name: "crates/x/src/a.rs:\(.):1: replace f\(.) -> bool with true", file: "crates/x/src/a.rs", package: "x", genre: "FnValue"}]'
    exit 0
fi
if [[ " $* " == *" --list "* ]]; then
    printf '%s' "${STUB_LIST-x.rs:1:1: replace f -> bool with true
}"
    exit 0
fi
out=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do [[ ${args[i]} == --output ]] && out=${args[i + 1]}; done
echo "$*" >"$out/stub-args"
if [[ -n ${STUB_TOTAL:-} ]]; then
    mkdir -p "$out/mutants.out"
    jq -n --argjson count "$STUB_TOTAL" '[range($count) | {}]' >"$out/mutants.out/mutants.json"
fi
if [[ -n ${STUB_PROGRESS_LOG:-} ]]; then
    printf '{"total_mutants":1}\n' >"$out/mutants.out/outcomes.json"
    # The child doesn't finish until the log proves the reporter tracked a partial result live.
    for ((i = 0; i < 250; i++)); do
        grep -Fq 'mutants-progress: 1 of 3 checked' "$STUB_PROGRESS_LOG" && break
        sleep 0.02
    done
    grep -Fq 'mutants-progress: 1 of 3 checked' "$STUB_PROGRESS_LOG" || exit 98
fi
if [[ -n ${STUB_OUTCOMES:-} ]]; then
    mkdir -p "$out/mutants.out"
    cp "$STUB_OUTCOMES" "$out/mutants.out/outcomes.json"
fi
exit "${STUB_RC:-0}"
S
chmod +x "$work/bin/cargo"
cp "$work/bin/cargo" "$work/bin/cargo-mutants" # the gate starts it itself, with its own CARGO
echo "diff --git a/x b/x" >"$work/diff.patch"
: >"$work/empty.patch"

# gate NAME WANT_RC RC OUTCOMES(file|-) MODE [args…]
n=0
gate() {
    local name=$1 want=$2 rc=$3 outcomes=$4 got
    shift 4
    n=$((n + 1))
    mkdir -p "$work/o$n"
    set +e
    (cd "$work" && PATH="$work/bin:$PATH" STUB_RC=$rc STUB_OUTCOMES=$([[ $outcomes == - ]] && echo "" || echo "$fx/$outcomes.json") \
        MUTANTS_SKIP_VT_LIB=1 MUTANTS_OUTPUT="$work/o$n" MUTANTS_TMPDIR="$work/tmp" "$root/ci/mutants-gate.sh" "$@" >"$work/log$n" 2>&1)
    got=$?
    set -e
    [[ $got -eq $want ]] || check "$name: gate exited $got, expected $want ($(cat "$work/log$n"))"
}

# pr mode: caught only, timeouts only (cargo-mutants exit 3) and unviable only pass; a missed mutant fails.
gate "pr caught-only" 0 0 caught-only pr "$work/diff.patch"
gate "pr caught+timeout (exit 3)" 0 3 caught-timeout pr "$work/diff.patch"
gate "pr timeout+missed (exit 3 but missed in outcomes)" 2 3 timeout-missed pr "$work/diff.patch"
gate "pr timeout+missed (exit 2)" 2 2 timeout-missed pr "$work/diff.patch"
gate "pr unviable-only" 0 0 unviable-only pr "$work/diff.patch"
gate "pr baseline failing (exit 4)" 4 4 - pr "$work/diff.patch"
gate "pr bad diff (exit 5)" 5 5 - pr "$work/diff.patch"
gate "pr bad diff (exit 6)" 6 6 - pr "$work/diff.patch"
gate "pr usage (exit 1)" 1 1 - pr "$work/diff.patch"
gate "pr internal (exit 70)" 1 70 - pr "$work/diff.patch"
gate "pr empty diff runs nothing" 0 99 - pr "$work/empty.patch"
[[ ! -e $work/o$((n))/stub-args ]] || check "an empty diff still started cargo-mutants"
STUB_LIST="" gate "pr diff without mutants builds nothing" 0 99 - pr "$work/diff.patch"
[[ ! -e $work/o$((n))/stub-args ]] || check "a diff without mutants still started a cargo-mutants run"
gate "pr extra args pass through" 0 0 caught-only pr "$work/diff.patch" --package foo
grep -q -- '--in-diff .* --package foo' "$work/o$n/stub-args" || check "pr: --in-diff and extra args missing: $(cat "$work/o$n/stub-args")"
grep -q -- '--jobs 2' "$work/o$n/stub-args" || check "pr: --jobs 2 missing"

# shard mode: results are published on 0, 2 and 3; anything else fails the shard.
STUB_TOTAL=3 gate "shard clean" 0 0 caught-only shard --shard 0/2 --part 0/3
grep -Fq 'mutants-progress: 3 of 3 checked' "$work/log$n" || check "a successful shard did not log its count"
STUB_TOTAL=0 gate "shard empty" 0 0 - shard --shard 0/2 --part 0/3
grep -Fq 'mutants-progress: 0 of 0 checked' "$work/log$n" || check "an empty shard did not log 0 of 0"
gate "shard missed (exit 2)" 0 2 timeout-missed shard --shard 0/2 --part 0/3
gate "shard timeouts (exit 3)" 0 3 caught-timeout shard --shard 0/2 --part 0/3
STUB_TOTAL=3 gate "shard baseline failing (exit 4)" 1 4 - shard --shard 0/2 --part 0/3
grep -Fq 'mutants-progress: 0 of 3 checked' "$work/log$n" || check "a failed baseline was counted as a mutant"
gate "shard internal (exit 70)" 1 70 - shard --shard 0/2 --part 0/3
STUB_TOTAL=1 gate "shard plan" 0 0 caught-only shard --shard 1/2 --part 2/3
grep -qE -- '--config .*/mutants.toml' "$work/o$n/stub-args" || check "shard: no narrowed config: $(cat "$work/o$n/stub-args")"
jq -e '.shard == 1 and .shards == 2 and .part == 2 and .parts == 3 and .total == 40 and (.mutants | length > 0)' \
    "$work/o$n/mutants.out/plan.json" >/dev/null || check "shard: no plan beside its results"
gate "shard without a part" 64 0 - shard --shard 0/2

# Exercise the same runner with a short interval, and require a partial count before the child can exit.
mkdir -p "$work/live"
# The stub deliberately reads the append-only progress log while its parent writes it.
# shellcheck disable=SC2094
if ! (cd "$work" && PATH="$work/bin:$PATH" STUB_TOTAL=3 STUB_PROGRESS_LOG="$work/live.log" \
    STUB_OUTCOMES="$fx/caught-only.json" python3 - "$root/ci/mutants-progress.py" "$work/live" <<'PY'
from pathlib import Path
import runpy
import sys

run = runpy.run_path(sys.argv[1])["run"]
output = Path(sys.argv[2])
sys.exit(run(output / "mutants.out", ["cargo", "mutants", "--output", str(output)], interval=0.02))
PY
) >"$work/live.log" 2>&1; then
    check "shard did not report progress while running ($(cat "$work/live.log"))"
fi
grep -Fq 'mutants-progress: 3 of 3 checked' "$work/live.log" || check "live shard did not log its final count"

# usage
n=$((n + 1))
if (cd "$work" && MUTANTS_SKIP_VT_LIB=1 "$root/ci/mutants-gate.sh" bogus >/dev/null 2>&1); then check "unknown mode passed"; fi

[[ $fail -eq 0 ]] && echo "mutants_gate: ok"
exit "$fail"
