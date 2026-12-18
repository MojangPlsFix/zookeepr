#!/usr/bin/env bash
# The mutation suite stays small and fast (D18a, PLAN §Mutation testing "Keeping runs fast"):
#   1. nextest profile `mutants` lists only lib/bin unit tests and integration targets named `fast_*`;
#   2. .cargo/mutants.toml never enables the `test-hooks` or `ui-test` features;
#   3. no `fast_*` target imports zookeepr_testkit (a path to the testkit's fixtures is not an import);
#   4. the profile's suite runs in <= 60 s (build excluded).
# Every build uses --no-default-features, as .cargo/mutants.toml does (no GPUI build for the app).
set -euo pipefail
# MUTANTS_FILTER_ROOT: check another workspace (ci/tests/mutants_filter.sh runs its fixture this way).
cd "${MUTANTS_FILTER_ROOT:-$(dirname "$0")/..}"
command -v jq >/dev/null || { echo "mutants-filter: jq is required" >&2; exit 1; }
budget=${MUTANTS_SUITE_BUDGET_SECONDS:-60}
bad=0
fail() { echo "mutants-filter: $*" >&2; bad=1; }

# 1. only unit tests and fast_* integration targets are selected
listing=$(cargo nextest list --profile mutants --workspace --no-default-features --message-format json) \
    || { echo "mutants-filter: \`cargo nextest list --profile mutants\` failed" >&2; exit 1; }
# `list` also names suites the filter emptied; only a suite with a selected test counts.
suites=$(jq -r '."rust-suites" | to_entries[]
    | select(.value.kind == "test" and ([.value.testcases[] | select(."filter-match".status == "matches")] | length > 0))
    | .value."binary-name"' <<<"$listing")
while IFS= read -r name; do
    [[ -z $name ]] && continue
    [[ $name == fast_* ]] || fail "profile mutants selects integration target '$name', which is not named fast_*"
done <<<"$suites"

# 2. features that switch the slow suites on
# (comments are stripped first: an exclusion's reason may name the features it is about)
if [[ -f .cargo/mutants.toml ]] && sed 's/[[:space:]]*#.*$//' .cargo/mutants.toml | grep -qE 'test-hooks|ui-test|--features|--all-features'; then
    fail ".cargo/mutants.toml enables features (test-hooks / ui-test / --features / --all-features): the mutation run must use default features"
fi

# 3. fast_* targets never import the testkit (the testkit drives real processes)
while IFS= read -r f; do
    [[ -z $f ]] && continue
    if grep -rqE '\bzookeepr_testkit\b' "$f"; then
        fail "$f is a fast_* target and imports zookeepr-testkit"
    fi
done < <(find crates -path '*/tests/fast_*' \( -name '*.rs' -o -type d \) -not -path '*/target/*' 2>/dev/null | sort)

# 4. wall time of the suite itself
cargo nextest run --profile mutants --workspace --no-default-features --no-tests=pass --no-run >/dev/null 2>&1 || true
start=$(date +%s)
NEXTEST_NO_TESTS=pass cargo nextest run --profile mutants --workspace --no-default-features --no-tests=pass >/dev/null 2>&1 || fail "the mutants suite fails"
elapsed=$(($(date +%s) - start))
((elapsed <= budget)) || fail "the mutants suite takes ${elapsed}s, budget ${budget}s"

if [[ $bad -eq 0 ]]; then echo "mutants-filter: ok (suite ${elapsed}s, budget ${budget}s)"; fi
exit "$bad"
