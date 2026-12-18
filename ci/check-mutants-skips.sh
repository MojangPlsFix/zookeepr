#!/usr/bin/env bash
# Skips need a reason (D18a, PLAN §Mutation testing "Skips need a reason").
#
#   ci/check-mutants-skips.sh           check; exit 1 and name every violation
#   ci/check-mutants-skips.sh --list    print `file:line<TAB>reason` for every skip (used by mutants-report.sh)
#
# Rust: every `#[mutants::skip]`, `#[mutants::exclude_re(..)]`, `#![mutants::skip]` and `cfg_attr(.., mutants::skip)`
# in crates/**/*.rs needs the line directly above to be `// mutants: <reason>` with a reason of >= 10 characters.
# .cargo/mutants.toml: every entry of `exclude_globs`, `exclude_re` and `skip_calls` carries a trailing `# reason`,
# one entry per line.
set -euo pipefail
# MUTANTS_SKIPS_ROOT: check another tree (ci/tests/mutants_skips.sh runs the fixtures this way).
cd "${MUTANTS_SKIPS_ROOT:-$(dirname "$0")/..}"

mode=check
[[ ${1:-} == --list ]] && mode=list

bad=0
violation() {
    echo "mutants-skips: $*" >&2
    bad=1
}

reason_re='^[[:space:]]*//[[:space:]]*mutants:[[:space:]]*(.{10,})$'

# ---- Rust attributes --------------------------------------------------------------------------------------
if [[ -d crates ]]; then
    while IFS=: read -r file line _; do
        prev=""
        if ((line > 1)); then prev=$(sed -n "$((line - 1))p" "$file"); fi
        if [[ $prev =~ $reason_re ]]; then
            reason=${BASH_REMATCH[1]}
        else
            reason=""
            violation "$file:$line: skip attribute without a \`// mutants: <reason of >= 10 characters>\` line directly above"
        fi
        [[ $mode == list ]] && printf '%s:%s\t%s\n' "$file" "$line" "${reason:-MISSING REASON}"
    done < <(grep -rnE '#!?\[.*mutants::(skip|exclude_re)' crates --include='*.rs' | sort -t: -k1,1 -k2,2n || true)
fi

# ---- .cargo/mutants.toml ----------------------------------------------------------------------------------------
cfg=.cargo/mutants.toml
if [[ -f $cfg ]]; then
    key_re='^[[:space:]]*(exclude_globs|exclude_re|skip_calls)[[:space:]]*=[[:space:]]*\[(.*)$'
    entry_re='^[[:space:]]*("([^"\\]|\\.)*"|'"'"'[^'"'"']*'"'"')[[:space:]]*,?[[:space:]]*#[[:space:]]*[^[:space:]]+'
    in_array=""
    n=0
    while IFS= read -r text || [[ -n $text ]]; do
        n=$((n + 1))
        if [[ -z $in_array ]]; then
            if [[ $text =~ $key_re ]]; then
                in_array=${BASH_REMATCH[1]}
                rest=${BASH_REMATCH[2]}
                # entries or the closing bracket on the opening line are not allowed: one entry per line.
                if [[ $rest =~ [^[:space:]] && ! $rest =~ ^[[:space:]]*# ]]; then
                    violation "$cfg:$n: put each \`$in_array\` entry on its own line with a \`# reason\`"
                    [[ $rest == *']'* ]] && in_array=""
                fi
            fi
            continue
        fi
        if [[ $text =~ ^[[:space:]]*\] ]]; then
            in_array=""
        elif [[ $text =~ ^[[:space:]]*(#.*)?$ ]]; then
            : # blank or comment line inside the array
        elif [[ $text =~ $entry_re ]]; then
            : # entry with a trailing reason
        else
            violation "$cfg:$n: \`$in_array\` entry without a trailing \`# reason\`: ${text#"${text%%[![:space:]]*}"}"
        fi
    done <"$cfg"
fi

if [[ $mode == check ]]; then
    [[ $bad -eq 0 ]] && echo "mutants-skips: ok"
    exit "$bad"
fi
