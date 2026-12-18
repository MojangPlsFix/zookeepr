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
[[ $1 == mutants ]] || { echo "stub cargo: unexpected $*" >&2; exit 99; }
if [[ " $* " == *" --list "* ]]; then
    printf '%s' "${STUB_LIST-x.rs:1:1: replace f -> bool with true
}"
    exit 0
fi
out=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do [[ ${args[i]} == --output ]] && out=${args[i + 1]}; done
echo "$*" >"$out/stub-args"
if [[ -n ${STUB_OUTCOMES:-} ]]; then
    mkdir -p "$out/mutants.out"
    cp "$STUB_OUTCOMES" "$out/mutants.out/outcomes.json"
fi
exit "${STUB_RC:-0}"
S
chmod +x "$work/bin/cargo"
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
gate "shard clean" 0 0 caught-only shard --shard 0/8
gate "shard missed (exit 2)" 0 2 timeout-missed shard --shard 0/8
gate "shard timeouts (exit 3)" 0 3 caught-timeout shard --shard 0/8
gate "shard baseline failing (exit 4)" 1 4 - shard --shard 0/8
gate "shard internal (exit 70)" 1 70 - shard --shard 0/8
gate "shard args" 0 0 caught-only shard --shard 3/8 --sharding round-robin --no-shuffle
grep -q -- '--shard 3/8 --sharding round-robin --no-shuffle' "$work/o$n/stub-args" || check "shard: arguments not passed: $(cat "$work/o$n/stub-args")"

# usage
n=$((n + 1))
if (cd "$work" && MUTANTS_SKIP_VT_LIB=1 "$root/ci/mutants-gate.sh" bogus >/dev/null 2>&1); then check "unknown mode passed"; fi

[[ $fail -eq 0 ]] && echo "mutants_gate: ok"
exit "$fail"
