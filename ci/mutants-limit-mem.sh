#!/usr/bin/env bash
# Target runner for mutation runs (D18a): `ci/mutants-limit-mem.sh <test-binary> <args…>` runs the test binary under an
# address-space limit. A mutant that turns a loop endless while it pushes into a Vec would otherwise eat the runner's
# memory within the test timeout (a 16 GB hosted runner then loses contact with GitHub and the whole shard is lost); with
# the limit the allocation fails, the test process aborts, and the mutant counts as caught. Only test binaries run
# under it (cargo-mutants' build processes do not), so compiling and linking are not limited.
# ci/mutants-gate.sh installs it with CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER; MUTANTS_TEST_MEM_KIB overrides the limit.
set -euo pipefail
ulimit -v "${MUTANTS_TEST_MEM_KIB:-4194304}"
exec "$@"
