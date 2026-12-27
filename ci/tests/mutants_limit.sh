#!/usr/bin/env bash
# ci/mutants-limit-mem.sh: the test-binary runner of mutation runs applies the address-space limit and passes the
# exit status and arguments through; ci/mutants-gate.sh installs it as the target runner.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
run=$root/ci/mutants-limit-mem.sh
fail=0
check() { echo "mutants_limit: FAIL: $*" >&2; fail=1; }

got=$("$run" bash -c 'ulimit -v')
[[ $got == 4194304 ]] || check "default limit is $got KiB, expected 4194304"
got=$(MUTANTS_TEST_MEM_KIB=1048576 "$run" bash -c 'ulimit -v')
[[ $got == 1048576 ]] || check "MUTANTS_TEST_MEM_KIB ignored: $got"
got=$("$run" bash -c 'echo "$1-$2"' _ a "b c")
[[ $got == "a-b c" ]] || check "arguments not passed through: $got"
set +e
"$run" bash -c 'exit 7'
rc=$?
set -e
[[ $rc -eq 7 ]] || check "exit status $rc, expected 7"
# An allocation beyond the limit fails instead of succeeding: the effect that turns an allocating endless loop into a caught mutant.
if MUTANTS_TEST_MEM_KIB=262144 "$run" python3 -c 'bytearray(1 << 30)' 2>/dev/null; then check "a 1 GiB allocation succeeded under a 256 MiB limit"; fi

# The gate installs it: a stub cargo sees the runner variable and finds it executable.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"
cat >"$work/bin/cargo" <<'S'
#!/usr/bin/env bash
[[ " $* " != *" --list "* ]] || { echo "x.rs:1:1: a mutant"; exit 0; }
[[ -x ${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER:-/nonexistent} ]] && echo "$CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER" >"$STUB_OUT"
exit 0
S
chmod +x "$work/bin/cargo"
cp "$work/bin/cargo" "$work/bin/cargo-mutants"
echo "diff --git a/x b/x" >"$work/diff"
(cd "$work" && PATH="$work/bin:$PATH" STUB_OUT="$work/runner" MUTANTS_SKIP_VT_LIB=1 MUTANTS_OUTPUT="$work/o" MUTANTS_TMPDIR="$work/tmp" "$root/ci/mutants-gate.sh" pr diff >/dev/null 2>&1)
[[ $(cat "$work/runner" 2>/dev/null) == "$run" ]] || check "the gate does not install ci/mutants-limit-mem.sh as the target runner"

[[ $fail -eq 0 ]] && echo "mutants_limit: ok"
exit "$fail"
