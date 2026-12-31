# zookeepr developer recipes (ROADMAP M0.B4, M0.B10; PLAN §Build, CI, packaging, dev setup).
# Linux/WSL recipes run under bash; the few Windows-side recipes (`fetch`, `build-win`) run under PowerShell.
# Recipes whose implementation lands with a later ROADMAP task fail with `available from <task>`.

set shell := ["bash", "-euo", "pipefail", "-c"]
set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]
# Python 3 is `python3` on Linux and `python` on Windows (the Store alias `python3.exe` may be a stub there).
python := if os_family() == "windows" { "python" } else { "python3" }

# ---- pins ---------------------------------------------------------------------------------------------------
# libghostty-vt 1.1.0: release.files.ghostty.org/libghostty-vt/<v>/ (hashes are the SHA256SUMS lines, re-computed).
export GHOSTTY_VT_VERSION := "1.1.0"
export GHOSTTY_VT_URL_BASE := "https://release.files.ghostty.org/libghostty-vt/1.1.0"
export GHOSTTY_VT_SRC_SHA256 := "e6bc7f1299b57c74c61fbf8d8a05cc102974d0a848731dae568bb7a362eee570"
export GHOSTTY_VT_DEPS_SHA256 := "a4165a3ad16193a0740eb77d1b1379d43cfd90f42d42a89bf74ce21794eb5ac8"
export GHOSTTY_VT_WIN_SHA256 := "60682358c929102311e06f73581359bbf2f14deeb6aa146ceb56d013755a2d7c"
# Microsoft.Windows.Console.ConPTY: the asset of the Windows Terminal release v1.25.3551.0 (a nuget.org copy is the same
# payload with a different signed container, so its nupkg hash differs). The two files we ship are pinned on their own as well.
export CONPTY_VERSION := "1.25.261221001"
export CONPTY_URL := "https://github.com/microsoft/terminal/releases/download/v1.25.3551.0/Microsoft.Windows.Console.ConPTY.1.25.261221001.nupkg"
export CONPTY_NUPKG_SHA256 := "96fed34fb8bc8b48eca8b092ca5a11ea39235938ad92827490a108877dcff237"
export CONPTY_DLL_SHA256 := "e8df1f6736d612ce87e98f297df525886cd2e084c63957fef9788c514e3b4eed"
export CONPTY_OPENCONSOLE_SHA256 := "2e5cc8d417a065b55815b5ad8e9ade134a7fe6f964025f4ca7a81f32fd67d952"
# Cargo tools installed with `just install-tools` (M0.B10).
CARGO_MUTANTS_VERSION := "27.1.0"
NEXTEST_VERSION := "0.9.154"
BINDGEN_CLI_VERSION := "0.73.2"
CARGO_DENY_VERSION := "0.22.3"
CARGO_ABOUT_VERSION := "0.9.3"
CARGO_XWIN_VERSION := "0.25.0"
# Unit + `fast_*` selection; the same expression as profile `mutants` in .config/nextest.toml (see the note there).
UNIT_FILTER := "kind(lib) | kind(bin) | (kind(test) & binary(/^fast_/))"
# The one build of every test recipe, `just e2e-build` and the CI archive. One feature set for the whole workspace:
# another one, or `-p` (which resolves the dependencies' features anew), compiles the crates once more
# (docs/research/dev-speed.md). What to compile is narrowed with `--lib` and `--test`, never with `-p`.
TEST_BUILD := "--locked --workspace --all-features"
# cargo-mutants floor for its per-mutant test timeout, seconds (PLAN §Mutation testing).
export CARGO_MUTANTS_MINIMUM_TEST_TIMEOUT := "10"

# ---- dogfooding (docs/dogfooding.md) ------------------------------------------------------------------------------
# Inside a zookeepr terminal (the daily-driver install) no recipe may reach the core hosting it: every recipe runs
# without the terminal's variables, and its bin dir leaves PATH, so dev builds, tests and their cores only ever see
# their own instance (DECISIONS, Agent decisions 2026-12-20: dogfooding). `just dogfood-check` proves it.
unexport ZOOKEEPR_SOCKET
unexport ZOOKEEPR_TERMINAL_ID
unexport ZOOKEEPR_ENV
unexport ZOOKEEPR_BIN_DIR
# Coding agents' shells set `CI`, and cargo then compiles without incremental compilation: 3 to 5 times as long after an
# edit. The workflows set CARGO_INCREMENTAL themselves.
unexport CI
_zk_bin := env('ZOOKEEPR_BIN_DIR', '')
_path_sep := if os_family() == "windows" { ";" } else { ":" }
_path_in := _path_sep + env('PATH', '') + _path_sep
_bin_entry := _path_sep + _zk_bin + _path_sep
# Twice: `replace` takes non-overlapping matches, so the second pass removes an entry the first one left adjacent.
export PATH := if _zk_bin == "" { env('PATH', '') } else { trim_start_match(trim_end_match(replace(replace(_path_in, _bin_entry, _path_sep), _bin_entry, _path_sep), _path_sep), _path_sep) }

# ---- git hooks (docs/RULES.md) ----------------------------------------------------------------------------------
# Every recipe run points git at .githooks/ in a checkout of this repository where core.hooksPath is unset (one `git
# config` call when it is set; `just hooks` does it explicitly). Never fails: outside a git checkout it does nothing.
_hooks := if os_family() == "windows" { "" } else { shell('git config --get core.hooksPath >/dev/null 2>&1 || { [ -d .githooks ] && [ "$(git rev-parse --show-toplevel 2>/dev/null)" = "$(pwd -P)" ] && git config --local core.hooksPath .githooks 2>/dev/null && echo "zk-hooks: core.hooksPath set to .githooks (docs/RULES.md; SKIP_ZK_HOOKS=1 skips a hook)" >&2; } || true') }

# ---- Windows dev loop (D17): absolute paths, `appendWindowsPath` may be off ------------------------------------
export WIN_CMD := "/mnt/c/Windows/System32/cmd.exe"
export WIN_POWERSHELL := "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe"
export WIN_CLONE := env('WIN_CLONE', 'C:\dev\zookeepr')
export WIN_BARE := env('WIN_BARE', 'C:\dev\zookeepr.git')

[private]
default:
    @just --list --unsorted

# ---- third-party artifacts --------------------------------------------------------------------------------------

# Download the SHA-256 pinned libghostty-vt source + deps, Windows zip and ConPTY nupkg into third_party/. Fails on a wrong hash.
[group('setup')]
[unix]
fetch:
    ci/fetch.sh

# Windows side: the ghostty-vt Windows zip and the ConPTY nupkg (SHA-256 pinned) into third_party\.
[group('setup')]
[windows]
fetch:
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File ci/fetch.ps1

# Prove `fetch` against a local mirror, offline: pinned hashes, cached = no download, tampered artifact or pin = refused.
[group('setup')]
[unix]
fetch-selftest:
    ci/fetch-selftest.sh

# Windows side: the same proof for ci/fetch.ps1 (the Windows zip and the ConPTY nupkg).
[group('setup')]
[windows]
fetch-selftest:
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File ci/fetch-selftest.ps1

# Install the pinned cargo tools (nextest, mutants, deny, about, xwin, bindgen-cli) and point git at the hooks.
[group('setup')]
install-tools: hooks
    cargo install --locked cargo-nextest@={{ NEXTEST_VERSION }} cargo-mutants@={{ CARGO_MUTANTS_VERSION }}
    cargo install --locked cargo-deny@={{ CARGO_DENY_VERSION }} cargo-about@={{ CARGO_ABOUT_VERSION }} \
        cargo-xwin@={{ CARGO_XWIN_VERSION }} bindgen-cli@={{ BINDGEN_CLI_VERSION }}

# Point git at .githooks/: pre-commit runs fmt, file sizes, AC ids and (for workflow changes) ci-lint; pre-push runs
# `just precheck` (docs/RULES.md). Any recipe does this once where it is unset; SKIP_ZK_HOOKS=1 skips a hook run.
[group('setup')]
hooks:
    @git config --get core.hooksPath >/dev/null || git config --local core.hooksPath .githooks
    @echo "core.hooksPath = $$(git config --get core.hooksPath) (docs/RULES.md)"

# Install bindgen-cli at its pin only (`just bindgen`, `just bindings-check`; CI's lint-linux job). libclang comes from the OS.
[group('setup')]
install-bindgen:
    cargo install --locked bindgen-cli@={{ BINDGEN_CLI_VERSION }}

# Build libghostty-vt.a from third_party/ with the offline `--system` deps (no network) into target/ghostty-vt/<target>/.
[group('setup')]
vt-lib target="x86_64-linux-gnu":
    #!/usr/bin/env bash
    set -euo pipefail
    v={{ GHOSTTY_VT_VERSION }}
    src=third_party/libghostty-vt-$v
    deps=third_party/libghostty-vt-$v-deps
    [[ -f $src/LIB_VERSION && -d $deps ]] || { echo "third_party/ is missing: run \`just fetch\`" >&2; exit 1; }
    out=$PWD/target/ghostty-vt/{{ target }}
    mkdir -p "$out" third_party/zig-cache/global
    # A dedicated global cache: only this source ever fills it, so Zig 0.17's `--system` crash on stray archives
    # (PACKAGING-LIBGHOSTTY.md) cannot happen. Delete third_party/zig-cache to start clean.
    root=$PWD
    cd "$src"
    ZIG_GLOBAL_CACHE_DIR=$root/third_party/zig-cache/global \
      zig build --prefix "$out" --cache-dir "$out/zig-cache" --system "$root/$deps" \
        -Demit-lib-vt -Doptimize=ReleaseFast -Dtarget={{ target }} -Dcpu=baseline
    ls -l "$out/lib/libghostty-vt.a"

# ---- build, run, test ------------------------------------------------------------------------------------------

# Build the workspace (debug).
[group('build')]
build *args:
    cargo build --locked --workspace {{ args }}

# Fully static musl `zookeepr` (release); C code compiles with `zig cc` (PLAN §Linux build).
[group('build')]
build-musl *args:
    CC_x86_64_unknown_linux_musl="$PWD/ci/zig-cc-musl.sh" cargo build --release --locked --target x86_64-unknown-linux-musl -p zookeepr {{ args }}

# Run zookeepr-app under WSLg with an isolated dev home (never your real one): `.dev-home`, or ZK_DEV_HOME. The app
# runs the `zookeepr` built beside it. ZK_DEV_APP runs that prebuilt app instead of building (`just dogfood-check`).
[group('run')]
dev *args:
    #!/usr/bin/env bash
    set -euo pipefail
    export ZOOKEEPR_HOME=${ZK_DEV_HOME:-$PWD/.dev-home}
    mkdir -p "$ZOOKEEPR_HOME"
    if [[ -n ${ZK_DEV_APP:-} ]]; then exec "$ZK_DEV_APP" {{ args }}; fi
    cargo build --locked -p zookeepr --bin zookeepr
    exec cargo run --locked -p zookeepr-app -- {{ args }}

# Same as `dev`, forced onto llvmpipe (software GL, no Vulkan): the "potato" run.
[group('run')]
wslg-soft *args:
    LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE='*' just dev {{ args }}

# Whole workspace under nextest, plus doctests (nextest does not run them). Zero tests is not an error until M1 adds some.
[group('test')]
test *args:
    cargo nextest run {{ TEST_BUILD }} --no-tests=pass {{ args }}
    just test-doc

# The doctests, which nextest does not run.
[group('test')]
test-doc:
    cargo test {{ TEST_BUILD }} --doc

# Unit tests and `fast_*` targets, the tier mutation testing runs (E2E.md §6).
[group('test')]
test-unit crate="":
    #!/usr/bin/env bash
    set -euo pipefail
    expr='{{ UNIT_FILTER }}'
    if [[ -n '{{ crate }}' ]]; then expr="($expr) & package({{ crate }})"; fi
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        # CI (ci/run-archived.sh): the unit and `fast_*` binaries of the build job's archive; nothing is compiled.
        mark=$(ci/holder-audit.sh mark)
        trap 'rc=$?; ci/holder-audit.sh check "$mark" || rc=1; exit $rc' EXIT
        ci/skips.sh cargo nextest run --archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap . \
            --profile default --no-tests=pass -E "$expr"
    else
        cargo build {{ TEST_BUILD }} -q --bin zk-holder-audit
        mark=$(ZOOKEEPR_TEST_BIN_DIR=${CARGO_TARGET_DIR:-target}/debug ci/holder-audit.sh mark)
        trap 'rc=$?; ZOOKEEPR_TEST_BIN_DIR=${CARGO_TARGET_DIR:-target}/debug ci/holder-audit.sh check "$mark" || rc=1; exit $rc' EXIT
        ci/skips.sh cargo nextest run {{ TEST_BUILD }} --profile default --no-tests=pass --lib --test 'fast_*' -E "$expr"
    fi

# Re-records the INT-06 git porcelain fixtures with the git on PATH (testing/E2E.md §4.1); `dir` defaults to the
# committed fixtures (crates/zookeepr/tests/fixtures/git/).
[group('test')]
git-fixtures-record dir="":
    sh crates/zookeepr/tests/fixtures/git/gen.sh {{ dir }}

# INT-06 for the git on PATH (one image of the git matrix): records its fixtures into a temp dir and runs the
# porcelain parsers over them, so upstream format drift fails here.
[group('test')]
git-fixtures-check:
    #!/usr/bin/env bash
    set -euo pipefail
    dir=$(mktemp -d); trap 'rm -rf "$dir"' EXIT
    sh crates/zookeepr/tests/fixtures/git/gen.sh "$dir"
    echo "git-fixtures-check: $(cat "$dir/git-version.txt")"
    export ZOOKEEPR_TEST_GIT_FIXTURES="$dir"
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        # CI (ci/run-archived.sh, the nightly `git-matrix`): the parser tests out of the build job's archive.
        cargo nextest run --archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap . \
            --no-tests=fail -E 'package(zookeepr) & binary(=fast_git_porcelain)'
    else
        cargo nextest run --locked -p zookeepr --test fast_git_porcelain
    fi

# Integration suites against real PTYs, sockets and git (INT-nn / area / nextest filter; --seed S, --partition P).
# Areas: core, pty, cli, git, agent, usage, wsl, app, ssh (ci/test-areas.txt), and test target names, `*` allowed.
# No argument, or `all`: every int suite.
[group('test')]
test-int *args:
    #!/usr/bin/env bash
    set -euo pipefail
    # ci/test-areas.txt: a name, then target patterns.
    declare -A suites=()
    while read -r name patterns; do
        [[ -z $name || $name == \#* ]] && continue
        suites[$name]=$patterns
    done < ci/test-areas.txt
    # `targets` are cargo's `--test` patterns (what is compiled) and nextest's filter; a raw filterset compiles everything.
    targets=() filters=() extra=()
    set -f
    set -- {{ args }}
    while (($#)); do
        case $1 in
            --seed) export ZOOKEEPR_TEST_SEED=$2; shift 2 ;;
            --partition) extra+=(--partition "$2"); shift 2 ;;
            all) shift ;;
            *)
                if [[ -n ${suites[$1]:-} ]]; then targets+=(${suites[$1]})
                elif [[ $1 == INT-* ]]; then echo "unknown suite $1" >&2; exit 2
                # Filtersets with parentheses can't pass through `{{ args }}` unquoted.
                elif [[ $1 =~ ^[a-z0-9_*]+$ ]]; then targets+=("$1")
                else filters+=("$1"); fi
                shift ;;
        esac
    done
    scope=()
    if ((${#targets[@]})); then
        ((${#filters[@]})) || for t in "${targets[@]}"; do scope+=(--test "$t"); done
        joined=$(IFS='|'; echo "${targets[*]}")
        filters+=("binary(/^(${joined//\*/.*})\$/)")
    fi
    # Every integration target: not a unit/fast_* target, not a journey, not the UI pixel suite.
    # (Regex matchers: nextest rejects an exact name that matches no binary, e.g. `ui` without `ui-test`.)
    expr='kind(test) & !binary(/^fast_/) & !binary(/^e2e_/) & !binary(/^ui$/)'
    if ((${#filters[@]})); then
        joined=$(printf ' | %s' "${filters[@]}")
        expr="kind(test) & !binary(/^ui$/) & (${joined:3})"
    fi
    # ZOOKEEPR_TEST_FILTER narrows the selection (ci/nightly-run.sh: the quarantine split, a job's own subset).
    [[ -z ${ZOOKEEPR_TEST_FILTER:-} ]] || expr="($expr) & ($ZOOKEEPR_TEST_FILTER)"
    export ZOOKEEPR_TEST_SCALE=${ZOOKEEPR_TEST_SCALE:-pr}
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        # CI (ci/run-archived.sh): the test binaries and target/e2e/bin/ come from the build job's archive, nothing is built.
        mark=$(ci/holder-audit.sh mark)
        trap 'rc=$?; ci/holder-audit.sh check "$mark" || rc=1; exit $rc' EXIT
        ci/skips.sh cargo nextest run --archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap . --no-tests=pass -E "$expr" "${extra[@]}"
    else
        just e2e-build
        [[ -z ${CARGO_TARGET_DIR:-} ]] || export ZOOKEEPR_TEST_BIN_DIR=${ZOOKEEPR_TEST_BIN_DIR:-$(realpath "$CARGO_TARGET_DIR")/e2e/bin}
        mark=$(ci/holder-audit.sh mark)
        trap 'rc=$?; ci/holder-audit.sh check "$mark" || rc=1; exit $rc' EXIT
        ci/skips.sh cargo nextest run {{ TEST_BUILD }} "${scope[@]}" --no-tests=pass -E "$expr" "${extra[@]}"
    fi

# The tests that need the `root` capability (testing/E2E.md §2.7), alone: AC-SEC-03's other-uid connection. Run as
# root, as CI's root step does, with ZOOKEEPR_TEST_CAPS=root so that a skip fails; a renamed test fails it too.
[group('test')]
test-root:
    #!/usr/bin/env bash
    set -euo pipefail
    select=(--no-tests=fail -E 'binary(=security_socket) & test(=other_uid_refused_by_peercred)')
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        ci/skips.sh cargo nextest run --archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap . "${select[@]}"
    else
        ci/skips.sh cargo nextest run {{ TEST_BUILD }} --test security_socket "${select[@]}"
    fi

# The test policy of CI's test-policy job (ci/test-policy.py: no retries, no testkit in fast_*, root-safe unit tests,
# no sleep over 100 ms, every integration target in a test-int area), its selftest first.
[group('test')]
test-policy:
    {{ python }} ci/affected.py --selftest
    {{ python }} ci/target-prune.py --selftest
    {{ python }} ci/size-check.py --selftest
    {{ python }} ci/test-policy.py --selftest
    {{ python }} ci/test-policy.py

# AGENTS.md stays short; project skills are loadable, linked and name real recipes and paths (ci/agent-docs-check.py).
[group('check')]
agent-docs:
    {{ python }} ci/agent-docs-check.py --selftest
    {{ python }} ci/agent-docs-check.py

# The website's demo without a browser: every point to its end, and everything that can be pressed once
# (ci/demo-walk/walk.js, needs node).
[group('check')]
demo-walk:
    node ci/demo-walk/walk.js

# Every changes/*.md is one short line, and product code that differs from `base` comes with one (ci/release-changes.py).
[group('check')]
changes-check base="origin/main":
    {{ python }} ci/release-changes.py --selftest
    {{ python }} ci/release-changes.py check --base {{ base }}

# E2E journeys (E2E-nn…, --tier fast|full, --seed S, --repeat N, --partition P); the default tier is fast.
[group('test')]
e2e *args:
    #!/usr/bin/env bash
    set -euo pipefail
    ids=() extra=() tier=fast repeat=1
    set -- {{ args }}
    while (($#)); do
        case $1 in
            --tier) tier=$2; shift 2 ;;
            --seed) export ZOOKEEPR_TEST_SEED=$2; shift 2 ;;
            --repeat) repeat=$2; shift 2 ;;
            --partition) extra+=(--partition "$2"); shift 2 ;;
            E2E-[0-9][0-9]) ids+=("test(/(^|::)e2e_${1#E2E-}_/)"); shift ;;
            all) shift ;;
            *) echo "unknown argument $1 (E2E-nn, all, --tier fast|full, --seed S, --repeat N, --partition P)" >&2; exit 2 ;;
        esac
    done
    [[ $tier == fast || $tier == full ]] || { echo "--tier fast|full" >&2; exit 2; }
    expr='binary(=e2e_journeys)'
    if ((${#ids[@]})); then
        joined=$(printf ' | %s' "${ids[@]}")
        expr="$expr & (${joined:3})"
    fi
    # A full-tier journey's name ends in `_full` (journey::Meta::validate).
    [[ $tier == full ]] || expr="$expr & !test(/_full\$/)"
    # ZOOKEEPR_TEST_FILTER narrows the selection (ci/nightly-run.sh: the quarantine split).
    [[ -z ${ZOOKEEPR_TEST_FILTER:-} ]] || expr="($expr) & ($ZOOKEEPR_TEST_FILTER)"
    export ZOOKEEPR_TEST_SCALE=${ZOOKEEPR_TEST_SCALE:-pr}
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        # CI (ci/run-archived.sh): the test binaries and target/e2e/bin/ come from the build job's archive, nothing is built.
        nextest=(cargo nextest run --archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap .)
    else
        just e2e-build
        [[ -z ${CARGO_TARGET_DIR:-} ]] || export ZOOKEEPR_TEST_BIN_DIR=${ZOOKEEPR_TEST_BIN_DIR:-$(realpath "$CARGO_TARGET_DIR")/e2e/bin}
        nextest=(cargo nextest run {{ TEST_BUILD }} --test e2e_journeys)
        "${nextest[@]}" --no-run
    fi
    # The selection must match something; a shard of it may be empty.
    no_tests=fail
    ((${#extra[@]} == 0)) || no_tests=pass
    mark=$(ci/holder-audit.sh mark)
    trap 'rc=$?; ci/holder-audit.sh check "$mark" || rc=1; exit $rc' EXIT
    for ((run = 1; run <= repeat; run++)); do
        ci/skips.sh "${nextest[@]}" --no-tests="$no_tests" -E "$expr" "${extra[@]}" \
            || { echo "artefacts: target/e2e-artifacts/<binary>/<test>/<seed>/summary.md" >&2; exit 1; }
    done

# The one run after the last edit (the zk-verify skill): format, then every test the files changed since `base` can break
# (ci/affected.py: by crate), one to three minutes on a warm build. Everything runs on the pull request once it is
# ready for review.
[group('test')]
test-affected base="":
    #!/usr/bin/env bash
    set -euo pipefail
    start=$SECONDS
    plan=$({{ python }} ci/affected.py plan {{ base }})
    eval "$plan"
    echo "affected: $files files; unit=$unit int=[$int] e2e=[$e2e] ui=$ui installers=$installers"
    cargo fmt --all -- --check
    if ((unit || ui)) || [[ -n $int$e2e ]]; then
        build=() exprs=()
        if ((unit)); then build+=(--lib --test 'fast_*'); exprs+=("({{ UNIT_FILTER }})"); fi
        if [[ $int == all ]]; then
            build+=(--tests)
            exprs+=("kind(test) & !binary(/^fast_/) & !binary(/^e2e_/) & !binary(/^ui$/)")
        elif [[ -n $int ]]; then
            for t in $int; do build+=(--test "$t"); done
            exprs+=("kind(test) & binary(/^(${int// /|})\$/)")
        fi
        if [[ -n $e2e ]]; then
            build+=(--test e2e_journeys)
            names=${e2e// /|}
            exprs+=("binary(=e2e_journeys) & test(/(^|::)e2e_(${names/#all/[0-9]+})_/) & !test(/_full\$/)")
        fi
        if ((ui)); then build+=(--test ui); fi
        just e2e-build
        cargo nextest run {{ TEST_BUILD }} "${build[@]}" --no-run
        echo "affected: compiled after $((SECONDS - start)) s"
        [[ -z ${CARGO_TARGET_DIR:-} ]] || export ZOOKEEPR_TEST_BIN_DIR=${ZOOKEEPR_TEST_BIN_DIR:-$(realpath "$CARGO_TARGET_DIR")/e2e/bin}
        if ((${#exprs[@]})); then
            expr=$(printf ' | (%s)' "${exprs[@]}")
            expr="(${expr:3})"
            ((scripts)) || expr+=" & !test(=no_part_of_a_script_takes_anything_of_the_users)"
            mark=$(ci/holder-audit.sh mark)
            trap 'rc=$?; ci/holder-audit.sh check "$mark" || rc=1; exit $rc' EXIT
            ci/skips.sh cargo nextest run {{ TEST_BUILD }} "${build[@]}" --no-tests=pass --status-level slow -E "$expr"
        fi
        if ((ui)); then just ui-test; fi
    fi
    if ((installers)); then just installers-check; fi
    if ((windows)); then echo "affected: platform code changed: it runs natively once per merge (the zk-verify skill, Windows)"; fi
    echo "affected: ok in $((SECONDS - start)) s"

# Dogfooding proof (docs/dogfooding.md): a canary instance with one shell terminal, then `just test-unit zookeepr`,
# `just test-int core`, `just e2e E2E-16`, a `just dev` launch (Windows: ci/dev-launch.ps1) and the holder audit with
# that terminal's variables; afterwards the canary's core, holder, terminal, state and hook files are untouched and
# it saw no connection. The dev launch needs a display (DISPLAY/WAYLAND_DISPLAY, else Xvfb). CI runs it from the test
# bundle (`ci/run-archived.sh test-bins dogfood-check`).
[group('test')]
dogfood-check:
    #!/usr/bin/env bash
    set -euo pipefail
    exe=""
    [[ ${OS:-} == Windows_NT ]] && exe=.exe
    out=${CARGO_TARGET_DIR:-target}/dogfood
    mkdir -p "$out"
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        cargo nextest list --archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap . \
            --run-ignored only -E 'binary(dogfood)' --message-format json > "$out/list.json"
        bin=$({{ python }} -c 'import json, sys; s = json.load(open(sys.argv[1]))["rust-suites"]; print(next(v["binary-path"] for v in s.values() if v["binary-name"] == "dogfood"))' "$out/list.json")
    else
        just e2e-build
        bin=$(cargo test {{ TEST_BUILD }} --test dogfood --no-run \
            --message-format=json | grep -F '"kind":["test"]' | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -n1)
    fi
    [[ -n $bin ]] || { echo "dogfood-check: no dogfood test binary" >&2; exit 1; }
    [[ ${OS:-} == Windows_NT ]] && bin=$(cygpath -u "${bin//\\\\/\\}")
    # Outside cargo and nextest: the workflows run nextest themselves, and on Windows a persistent core cannot start in
    # cargo's kill-on-close job. A copy, since the workflows' archive extraction rewrites target/debug; on Windows with
    # the ghostty-vt.dll it loads.
    cp -f "$bin" "$out/dogfood$exe"
    shopt -s nullglob
    for dll in "${CARGO_TARGET_DIR:-target}"/debug/*.dll; do cp -f "$dll" "$out/"; done
    "$out/dogfood$exe" --ignored --exact dogfood_check --nocapture --test-threads=1

# Build the binaries under test into target/e2e/bin/: `zookeepr` with `test-hooks`, the app with its test features,
# and the testkit helpers (zk-test-block, zk-test-serve, zk-emit, zk-fake-harness, git-shim).
[group('test')]
e2e-build:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build {{ TEST_BUILD }} --bins
    # A per-agent CARGO_TARGET_DIR (zk-parallel-agents skill, Disk) gets its own e2e/bin; test-int and e2e point the tests at it.
    tgt=${CARGO_TARGET_DIR:-target}
    out=$tgt/e2e/bin
    exe=""
    [[ ${OS:-} == Windows_NT ]] && exe=.exe
    mkdir -p "$out"
    for bin in zookeepr zk-test-block zk-test-serve zk-emit zk-fake-harness zk-holder-audit git-shim zookeepr-app; do
        cp -f "$tgt/debug/$bin$exe" "$out/$bin$exe.tmp"
        # Every core a test starts hashes and copies its program, which debug info makes three times as large.
        [[ -n $exe ]] || strip --strip-debug "$out/$bin$exe.tmp"
        mv -f "$out/$bin$exe.tmp" "$out/$bin$exe"
    done
    # Windows: the daemon copies the sidecars the build put beside the binaries (ghostty-vt.dll, conpty\) into its
    # versioned directory (ipc/launch/copy.rs SIDECARS).
    shopt -s nullglob
    for dll in "$tgt"/debug/*.dll; do cp -f "$dll" "$out/"; done
    [[ ! -d $tgt/debug/conpty ]] || cp -rf "$tgt/debug/conpty" "$out/"
    # The copied `zookeepr` must be the test-hooks build (the next plain build overwrites target/debug/zookeepr).
    grep -qaF ZOOKEEPR_TEST_CLOCK "$out/zookeepr$exe" || { echo "e2e-build: $out/zookeepr$exe has no test hooks" >&2; exit 1; }
    echo "e2e-build: $out"

# Release binaries (or the given ones) contain no name of ci/test-hook-names.txt, and no release feature graph
# enables `test-hooks` or `ui-test` (AC-ENV-18, AC-BUILD-19).
[group('check')]
no-test-hooks *bins:
    #!/usr/bin/env bash
    set -euo pipefail
    bins=({{ bins }})
    if ((${#bins[@]} == 0)); then
        cargo build --release --locked -p zookeepr -p zookeepr-app
        bins=(target/release/zookeepr target/release/zookeepr-app)
    fi
    mapfile -t names < <(grep -v '^[[:space:]]*#' ci/test-hook-names.txt | sed '/^[[:space:]]*$/d')
    ((${#names[@]} > 0)) || { echo "no-test-hooks: ci/test-hook-names.txt lists nothing" >&2; exit 1; }
    status=0
    for bin in "${bins[@]}"; do
        [[ -f $bin ]] || { echo "no-test-hooks: $bin is missing" >&2; exit 1; }
        for name in "${names[@]}"; do
            if grep -qaF -- "$name" "$bin"; then
                echo "no-test-hooks: $bin contains \`$name\`" >&2
                status=1
            fi
        done
    done
    for target in x86_64-unknown-linux-gnu x86_64-unknown-linux-musl x86_64-pc-windows-msvc; do
        tree=$(cargo tree --locked -e normal,build,features -p zookeepr -p zookeepr-app --target "$target" --prefix none)
        for feature in test-hooks ui-test; do
            if grep -q "feature \"$feature\"" <<<"$tree"; then
                echo "no-test-hooks: the $target release feature graph enables \`$feature\`" >&2
                status=1
            fi
        done
    done
    ((status == 0)) && echo "no-test-hooks: ok (${#names[@]} names, ${bins[*]})"
    exit "$status"

# What a release build ignores (AC-CORE-48, AC-SEC-11): the tests of `release_build` against the binary `just
# no-test-hooks` checked (default: the release build of this tree). Linux.
[group('test')]
release-allowlist bin="":
    #!/usr/bin/env bash
    set -euo pipefail
    bin='{{ bin }}'
    args=(--run-ignored all -E 'binary(release_build)')
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        [[ -n $bin ]] || { echo "release-allowlist: name the release binary" >&2; exit 2; }
        args+=(--archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap .)
    else
        if [[ -z $bin ]]; then
            cargo build --release --locked -p zookeepr
            bin=${CARGO_TARGET_DIR:-target}/release/zookeepr
        fi
        just e2e-build
        [[ -z ${CARGO_TARGET_DIR:-} ]] || export ZOOKEEPR_TEST_BIN_DIR=${ZOOKEEPR_TEST_BIN_DIR:-$(realpath "$CARGO_TARGET_DIR")/e2e/bin}
        args+=(--locked --workspace --features zookeepr/test-hooks,zookeepr-testkit/test-hooks,zookeepr-app/int-tests)
    fi
    mark=$(ci/holder-audit.sh mark)
    trap 'rc=$?; ci/holder-audit.sh check "$mark" || rc=1; exit $rc' EXIT
    ZOOKEEPR_TEST_RELEASE_BIN=$(realpath "$bin") cargo nextest run "${args[@]}"

# Traceability lint (testing/E2E.md §6, §7): §7 ids exist, every e2e/integration/windows/wsl criterion is assigned,
# every due journey has `e2e_<nn>_*` tests whose AC tags match its §7.2 row. In the milestone in progress a journey
# is due once the ROADMAP tasks naming it are ticked (all tasks if none does). `--milestone M3` lints as if M3 were in progress.
[group('test')]
e2e-coverage *args:
    {{ python }} ci/e2e-coverage.py --selftest
    {{ python }} ci/e2e-coverage.py {{ args }}

# The Linux side of the WSL tests (testing/E2E.md §5.3): the musl `zookeepr` with `test-hooks` and the testkit helpers,
# stripped, into target/e2e/bin/linux/ (the app's deploy finds `linux/zookeepr` beside it; the tests pipe the helpers
# into the distro). CI ships the directory to the Windows job as `test-bins-wsl`.
[group('test')]
e2e-build-wsl:
    #!/usr/bin/env bash
    set -euo pipefail
    target=x86_64-unknown-linux-musl
    export CC_x86_64_unknown_linux_musl="$PWD/ci/zig-cc-musl.sh"
    cargo build --locked --target "$target" -p zookeepr --features test-hooks
    cargo build --locked --target "$target" -p zookeepr-testkit --bins
    tgt=${CARGO_TARGET_DIR:-target}
    out=$tgt/e2e/bin/linux
    mkdir -p "$out"
    for bin in zookeepr zk-test-block zk-emit zk-fake-harness zk-probe git-shim; do
        cp -f "$tgt/$target/debug/$bin" "$out/$bin.tmp"
        strip --strip-debug "$out/$bin.tmp"
        mv -f "$out/$bin.tmp" "$out/$bin"
    done
    grep -qaF ZOOKEEPR_TEST_CLOCK "$out/zookeepr" || { echo "e2e-build-wsl: $out/zookeepr has no test hooks" >&2; exit 1; }
    echo "e2e-build-wsl: $out"

# The WSL tests on Windows (testing/E2E.md §3.3, §5.3): `binary(e2e_wsl)` (without its `_wsl2` tests unless --wsl2)
# and int_wsl_deploy, against the distros of ci/wsl/setup.ps1 named by ZOOKEEPR_TEST_WSL_DISTRO, _SECOND, _NOINTEROP.
# Needs target/e2e/bin/linux/ (`just e2e-build-wsl` on Linux). From the WSL dev box: `just win-e2e-wsl`.
[group('test')]
e2e-wsl *args:
    #!/usr/bin/env bash
    set -euo pipefail
    [[ ${OS:-} == Windows_NT ]] || { echo "e2e-wsl runs on Windows; from WSL use \`just win-e2e-wsl\`" >&2; exit 2; }
    wsl2=0 ids=()
    set -- {{ args }}
    while (($#)); do
        case $1 in
            --wsl2) wsl2=1; shift ;;
            E2E-[0-9][0-9]) ids+=("test(/(^|::)e2e_${1#E2E-}_/)"); shift ;;
            *) echo "unknown argument $1 (--wsl2, E2E-nn)" >&2; exit 2 ;;
        esac
    done
    tgt=${CARGO_TARGET_DIR:-target}
    [[ -f $tgt/e2e/bin/linux/zookeepr ]] || { echo "e2e-wsl: $tgt/e2e/bin/linux/zookeepr is missing: run \`just e2e-build-wsl\` on Linux" >&2; exit 1; }
    export ZOOKEEPR_TEST_WSL_DISTRO=${ZOOKEEPR_TEST_WSL_DISTRO:-zk-e2e-ubuntu}
    export ZOOKEEPR_TEST_WSL_SECOND=${ZOOKEEPR_TEST_WSL_SECOND:-zk-e2e-second}
    export ZOOKEEPR_TEST_WSL_NOINTEROP=${ZOOKEEPR_TEST_WSL_NOINTEROP:-zk-e2e-nointerop}
    expr='binary(/^e2e_wsl$/) | binary(/^int_wsl_deploy$/)'
    if ((${#ids[@]})); then
        joined=$(printf ' | %s' "${ids[@]}")
        expr="binary(/^e2e_wsl$/) & (${joined:3})"
    fi
    # A WSL2-only test's name contains `_wsl2` (journey::Meta::validate).
    ((wsl2)) || expr="($expr) & !test(/_wsl2/)"
    [[ -z ${ZOOKEEPR_TEST_FILTER:-} ]] || expr="($expr) & ($ZOOKEEPR_TEST_FILTER)"
    export ZOOKEEPR_TEST_SCALE=${ZOOKEEPR_TEST_SCALE:-pr}
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        ci/skips.sh cargo nextest run --archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap . \
            --no-tests=fail -E "$expr"
    else
        just e2e-build
        ci/skips.sh cargo nextest run {{ TEST_BUILD }} --test e2e_wsl --test int_wsl_deploy --no-tests=fail -E "$expr"
    fi

# Shell preamble of every UI recipe: unsets the variables that change glyph rasterization or adapter choice
# (ui/TEST-PLAN.md §1.2 rule 3), and on WSL skips the Dozen Vulkan ICD the way the app's re-exec does (D25a). Then the
# binaries the suite starts (`just e2e-build`, or CI's bundle): the real core with `test-hooks` (FakeCore seeds its
# statuses on the virtual clock), `zk-emit`, `zk-test-block` and `zk-fake-harness`.
UI_PREAMBLE := '''
unset GPUI_FONTS_GAMMA GPUI_FONTS_GRAYSCALE_ENHANCED_CONTRAST GPUI_FONTS_SUBPIXEL_ENHANCED_CONTRAST GPUI_DEVICE_ID
if [[ -n ${WSL_DISTRO_NAME:-} || -e /proc/sys/fs/binfmt_misc/WSLInterop ]] \
   && [[ -z ${VK_LOADER_DRIVERS_DISABLE:-}${VK_LOADER_DRIVERS_SELECT:-}${VK_DRIVER_FILES:-}${VK_ICD_FILENAMES:-} ]]; then
    export VK_LOADER_DRIVERS_DISABLE='*dzn*'
fi
# wgpu looks at the GL adapters too, whichever it then takes, and Mesa's D3D12 one can crash the process on WSL.
if [[ -n ${WSL_DISTRO_NAME:-} || -e /proc/sys/fs/binfmt_misc/WSLInterop ]]; then export LIBGL_ALWAYS_SOFTWARE=1; fi
ui_cargo=(cargo test ''' + TEST_BUILD + ''' --test ui)
if [[ -z ${ZOOKEEPR_TEST_BIN_DIR:-} ]]; then
    [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]] || just e2e-build
    ZOOKEEPR_TEST_BIN_DIR=$(cd "${CARGO_TARGET_DIR:-target}/e2e/bin" && pwd)
    [[ ${OS:-} != Windows_NT ]] || ZOOKEEPR_TEST_BIN_DIR=$(cygpath -w "$ZOOKEEPR_TEST_BIN_DIR")
    export ZOOKEEPR_TEST_BIN_DIR
fi
'''

# Prints the backend/adapter line and the 10 slowest tests; the whole suite must finish within `limits.suite_budget_s`.
# Pixel/UI suite: `just ui-test [area|ac_id…] [--repeat N]` (area = tok, type, rail, …, smoke, perf).
[group('ui')]
ui-test *args:
    #!/usr/bin/env bash
    set -euo pipefail
    {{ UI_PREAMBLE }}
    filters=() repeat=1 elapsed=0
    # As many as the cores, 8 at most: a case shares them with its cores' processes, and more at once make each one
    # take longer than max_test_ms on a hosted runner's 4. Windows runs 4, and 3 on 4 cores.
    threads=$(nproc)
    ((threads < 8)) || threads=8
    set -- {{ args }}
    while (($#)); do
        case $1 in
            --repeat) repeat=$2; shift 2 ;;
            ac_*|harness_*|smoke_*|perf_*|a11y_*) filters+=("$1"); shift ;;
            type) filters+=("type_::"); shift ;;
            *) filters+=("$1::"); shift ;;
        esac
    done
    # The binary itself, from the package directory as cargo runs it. On Windows cargo would run it inside its
    # kill-on-close job, which would hold every core the suite starts (persistence `degraded`, as under any such host).
    if [[ -n ${ZOOKEEPR_NEXTEST_ARCHIVE:-} ]]; then
        # CI (ci/run-archived.sh): out of the build job's archive; nothing is compiled.
        exe=$(cargo nextest list --archive-file "$ZOOKEEPR_NEXTEST_ARCHIVE" --extract-to . --extract-overwrite --workspace-remap . \
            --list-type binaries-only -E 'binary(=ui)' --message-format json \
            | {{ python }} -c 'import json, sys; print(next(v["binary-path"] for v in json.load(sys.stdin)["rust-binaries"].values() if v["binary-name"] == "ui"))' | tr -d '\r')
    else
        "${ui_cargo[@]}" --no-run
        exe=$("${ui_cargo[@]}" --no-run --message-format=json 2>/dev/null | grep -F '"kind":["test"]' \
            | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -n1 | sed 's/\\\\/\\/g')
    fi
    [[ -n $exe ]] || { echo "ui-test: no ui test executable" >&2; exit 1; }
    run_ui=(env -C crates/zookeepr-app "$exe")
    if [[ $OSTYPE == msys* || $OSTYPE == cygwin* ]]; then
        # ghostty-vt.dll lies beside the binaries under test.
        run_ui=(env -C crates/zookeepr-app "PATH=$(cygpath -u "$ZOOKEEPR_TEST_BIN_DIR"):$PATH" "$(cygpath -u "$exe")")
        threads=4
        (($(nproc) > 4)) || threads=3
    fi
    rm -rf target/ui-timings
    budget=$(sed -n 's/^suite_budget_s *= *\([0-9]*\).*/\1/p' docs/ui/ui-spec.toml)
    status=0
    for ((run = 1; run <= repeat; run++)); do
        start=$(date +%s)
        ci/skips.sh "${run_ui[@]}" --test-threads "$threads" "${filters[@]}" || status=$?
        elapsed=$(( $(date +%s) - start ))
        ((status == 0)) || break
    done
    if ((status != 0)); then
        echo "ui-test: the ui test binary exited with status $status" >&2
        # A Windows binary that cannot load a DLL exits without a word: name the missing ones.
        if [[ $OSTYPE == msys* ]]; then ldd "$(cygpath -u "$exe")" 2>&1 | grep -i 'not found' >&2 || true; fi
    fi
    # The `unit` ACs live in src/ (TEST-PLAN §2.1) and run with `just test-unit`, as every unit test does.
    ((${#filters[@]})) || just ui-coverage || status=$?
    echo "--- $(cat target/ui-timings/adapter.txt 2>/dev/null || echo 'backend=unknown (no shot rendered)')"
    echo "--- 10 slowest (ms):"
    find target/ui-timings -type f ! -name adapter.txt -exec cat {} + 2>/dev/null | sort -rn | head -10 || true
    # The budget is ui-linux's (TEST-PLAN §8); elsewhere the time is reported only.
    if ((status == 0 && ${#filters[@]} == 0 && elapsed > budget)) && [[ $OSTYPE == linux* ]]; then
        echo "UI suite took ${elapsed} s > suite_budget_s ${budget} (TEST-PLAN §8)" >&2; status=1
    fi
    echo "--- suite: ${elapsed} s (budget ${budget} s on Linux)"
    exit "$status"

# Frame times of the terminal, the panel and the tab strip on a software renderer (M5.U2), release build: llvmpipe
# (lavapipe) on Linux, WARP (`GPUI_DEVICE_ID` 008c through wgpu's D3D12) on Windows. Prints the docs/perf.md table.
# gpui_renderer_wgpu 0.3.0 asks wgpu for Vulkan and GL only, so WARP (a D3D12 adapter) is never listed: on Windows the
# run builds against a throwaway copy with D3D12 added (as `just perf`'s WARP app; nothing is vendored) and puts
# Cargo.lock back afterwards.
[group('ui')]
ui-frames:
    #!/usr/bin/env bash
    set -euo pipefail
    {{ UI_PREAMBLE }}
    if [[ ${OS:-} == Windows_NT ]]; then
        export GPUI_DEVICE_ID=008c ZOOKEEPR_TEST_UI_ADAPTER='Basic Render'
        src=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/gpui_renderer_wgpu-0.3.0 | head -n1)
        warp=$(dirname "$PWD")/zk-warp-wgpu
        rm -rf "$warp" && cp -r "$src" "$warp"
        sed -i 's/backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,/backends: wgpu::Backends::VULKAN | wgpu::Backends::GL | wgpu::Backends::DX12,/' "$warp/src/wgpu_context.rs"
        grep -q 'Backends::GL | wgpu::Backends::DX12' "$warp/src/wgpu_context.rs" || { echo "ui-frames: the wgpu instance line moved" >&2; exit 1; }
        trap 'git checkout -q -- Cargo.lock; rm -rf "$warp"' EXIT
        ZOOKEEPR_TEST_UI_BACKEND=gpu-headless cargo test --release -p zookeepr-app --no-default-features --features ui-test --test ui \
            --config "patch.crates-io.gpui_renderer_wgpu.path='$(cygpath -m "$warp")'" \
            -- --ignored --exact frames::ui_frames --nocapture
        exit
    else
        icd=$(ls /usr/share/vulkan/icd.d/lvp_icd.*.json 2>/dev/null | head -n1)
        [[ -n $icd ]] || { echo "lavapipe ICD not found: install mesa-vulkan-drivers" >&2; exit 1; }
        export VK_DRIVER_FILES=$icd ZOOKEEPR_TEST_UI_ADAPTER='llvmpipe,(vulkan)'
    fi
    # Without the feature `quiet`, which leaves out the line that names the adapter.
    ZOOKEEPR_TEST_UI_BACKEND=gpu-headless cargo test --locked --release -p zookeepr-app --no-default-features --features test-hooks --test ui \
        -- --ignored --exact frames::ui_frames --nocapture

# Render UI scenarios (default: all) at every fixture scale to target/ui-shots/<platform>/ without asserting.
[group('ui')]
ui-shots *scenarios:
    #!/usr/bin/env bash
    set -euo pipefail
    {{ UI_PREAMBLE }}
    list=$(echo {{ scenarios }} | tr ' ' ',')
    ZOOKEEPR_TEST_UI_SHOTS=${list:-all} "${ui_cargo[@]}" -- --ignored --exact ui_shots --nocapture

# Run ui-test with the report on: target/ui-report/index.html + results.json (mockup ↔ render ↔ diff).
[group('ui')]
ui-report *args:
    #!/usr/bin/env bash
    set -euo pipefail
    {{ UI_PREAMBLE }}
    rm -rf target/ui-report
    status=0
    ZOOKEEPR_TEST_UI_REPORT=1 just ui-test {{ args }} || status=$?
    ZOOKEEPR_TEST_UI_REPORT=1 "${ui_cargo[@]}" -- --ignored --exact ui_report_index --nocapture --quiet | grep index.html
    echo "results: $PWD/target/ui-report/results.json"
    exit "$status"

# Write candidate goldens to tests/ui/golden/pending/<platform>/ (approval is the user's, never an agent's).
[group('ui')]
ui-golden-update +scenarios:
    #!/usr/bin/env bash
    set -euo pipefail
    {{ UI_PREAMBLE }}
    list=$(echo {{ scenarios }} | tr ' ' ',')
    ZOOKEEPR_TEST_UI_GOLDEN_UPDATE=$list "${ui_cargo[@]}" -- --ignored --exact ui_golden_update --nocapture

# DECISION=<D/R ref> for a design change (default "initial"). Refuses to run without an interactive confirmation.
# USER ONLY: promote pending goldens to tests/ui/golden/<platform>/ and record them in APPROVALS.toml.
[group('ui')]
ui-golden-approve +scenarios:
    #!/usr/bin/env bash
    set -euo pipefail
    case $(uname -s) in Linux) platform=linux ;; Darwin) platform=macos ;; *) platform=windows ;; esac
    dir=crates/zookeepr-app/tests/ui/golden
    [[ -t 0 ]] || { echo "ui-golden-approve is user-only and needs an interactive terminal" >&2; exit 1; }
    read -r -p "Approve goldens for '{{ scenarios }}' as the user? Type 'approve': " answer
    [[ $answer == approve ]] || { echo "not approved" >&2; exit 1; }
    mkdir -p "$dir/$platform"
    for scenario in {{ scenarios }}; do
        shopt -s nullglob
        files=("$dir/pending/$platform/$scenario@"*.png)
        ((${#files[@]})) || { echo "no pending golden for $scenario (run just ui-golden-update $scenario)" >&2; exit 1; }
        for file in "${files[@]}"; do
            name=$(basename "$file")
            scale=${name#"$scenario@"}; scale=${scale%.png}
            mv "$file" "$dir/$platform/$name"
            sha=$(sha256sum "$dir/$platform/$name" | cut -d' ' -f1)
            printf '\n[[approval]]\nscenario = "%s"\nplatform = "%s"\nscale = %s\nsha256 = "%s"\napproved_by = "user"\ndate = "%s"\ndecision = "%s"\n' \
                "$scenario" "$platform" "$( [[ $scale == *.* ]] && echo "$scale" || echo "$scale.0" )" "$sha" "$(date +%F)" "${DECISION:-initial}" \
                >> "$dir/APPROVALS.toml"
            echo "approved $platform/$name ($sha)"
        done
    done

# UI traceability lint (TEST-PLAN §6): every due UI criterion (earlier milestones; in the current one once every
# task of it in its Source is ticked, or all the milestone's tasks if it names none) has an `fn ac_<area>_<nn>…` test, scenarios and
# fixtures agree with ACCEPTANCE; the gaps present at its introduction are in ci/ui-coverage-allow.txt (shrink-only).
[group('ui')]
ui-coverage *args:
    {{ python }} ci/ui-coverage.py --selftest
    {{ python }} ci/ui-coverage.py {{ args }}

# ACs in scope for a task (M1.U4), an area (rail) or a milestone (M1), with scenario and method (TEST-PLAN §6).
[group('ui')]
ui-acs target:
    #!/usr/bin/env python3
    import re, sys
    target = "{{ target }}"
    acc = open("docs/ui/ACCEPTANCE.md", encoding="utf-8").read().splitlines()
    plan = open("docs/ui/TEST-PLAN.md", encoding="utf-8").read().splitlines()
    cells = lambda line: [c.strip() for c in line.strip().strip("|").split("|")]
    mnum = lambda m: int(m[1:]) if re.fullmatch(r"M\d+", m or "") else 99
    acs, scenarios, section = [], {}, ""
    for line in acc:
        if line.startswith("### "):
            section = line
        if line.startswith("| AC-"):
            c = cells(line)
            acs.append(dict(id=c[0], text=c[1], scen=c[2], method=c[3], refs=c[4], ms=c[5], area=c[0].split("-")[1].lower()))
        elif line.startswith("| `") and "Scenarios" not in section:
            c = cells(line)
            avail = next((x for x in c[1:] if re.fullmatch(r"M\d+", x)), None)
            if avail:
                scenarios[c[0].strip("`")] = (avail, "Mockup scenarios" in section)
    def task_areas(task):
        for line in plan:
            if line.startswith("| **" + task + "**") or line.startswith("| " + task + " "):
                return set(re.findall(r"`(\w+?)_?\.rs`", cells(line)[1]))
        return set()
    if re.fullmatch(r"M\d+", target):
        scope, milestone = [a for a in acs if a["ms"] == target], target
    elif re.fullmatch(r"M\d+\.\w+", target):
        milestone, areas = target.split(".")[0], task_areas(target)
        scope = [a for a in acs if re.search(re.escape(target) + r"\b", a["refs"]) or (a["area"] in areas and a["ms"] == milestone)]
    else:
        milestone = None
        scope = [a for a in acs if a["area"] == target.lower()]
    if not scope:
        sys.exit(f"no ACs for {target!r}")
    for a in scope:
        print(f"{a['id']:<13} {a['ms']:<4} {a['method']:<22} {a['scen']}")
        if milestone and a["scen"].startswith("all mockup scenarios"):
            excluded = set(re.findall(r"`([^`]+)`", a["scen"]))
            runs = sorted(s for s, (av, mock) in scenarios.items() if mock and mnum(av) <= mnum(milestone) and s not in excluded)
            print(f"{'':<13} runs on ({milestone}): {', '.join(runs) or 'none yet'}")
    print(f"{len(scope)} AC(s)")

# Local UI run forced onto lavapipe (Vulkan on llvmpipe), asserting that adapter.
[group('ui')]
ui-soft-vk *args:
    #!/usr/bin/env bash
    set -euo pipefail
    icd=$(ls /usr/share/vulkan/icd.d/lvp_icd.*.json 2>/dev/null | head -n1)
    [[ -n $icd ]] || { echo "lavapipe ICD not found: install mesa-vulkan-drivers" >&2; exit 1; }
    VK_DRIVER_FILES=$icd ZOOKEEPR_TEST_UI_BACKEND=gpu-headless ZOOKEEPR_TEST_UI_ADAPTER='llvmpipe,(vulkan)' just ui-test {{ args }}

# Without a system libEGL, ci/fetch-egl.sh extracts a copy into target/egl (b-gpui.md §4.5); EGL_DIR=<dir with
# usr/lib64 + usr/share/glvnd> points at another one.
# Local UI run forced onto llvmpipe GL through headless EGL (no display, no Vulkan), asserting that adapter.
[group('ui')]
ui-soft-gl *args:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! ldconfig -p 2>/dev/null | grep -q 'libEGL\.so\.1'; then
        egl=$(realpath -m "${EGL_DIR:-target/egl}")
        [[ -e $egl/usr/lib64/libEGL.so.1 ]] || { echo "libEGL.so.1 missing: install libegl1 libegl-mesa0 (or mesa-libEGL libglvnd-egl), run ci/fetch-egl.sh (Fedora, no sudo) or set EGL_DIR" >&2; exit 1; }
        export LD_LIBRARY_PATH=$egl/usr/lib64${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
        export __EGL_VENDOR_LIBRARY_DIRS=$egl/usr/share/glvnd/egl_vendor.d
    fi
    env -u WAYLAND_DISPLAY -u DISPLAY VK_LOADER_DRIVERS_DISABLE='*' LIBGL_ALWAYS_SOFTWARE=1 \
        ZOOKEEPR_TEST_UI_BACKEND=gpu-headless ZOOKEEPR_TEST_UI_ADAPTER='llvmpipe,(gl)' just ui-test {{ args }}

# Format check, clippy with warnings denied, cargo-deny.
[group('check')]
lint:
    cargo fmt --all -- --check
    {{ python }} ci/file-size-check.py
    {{ python }} ci/owned-files-check.py
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo deny check

# Format the workspace.
[group('check')]
fmt:
    cargo fmt --all

# The pre-push hook (docs/RULES.md): every CI check that needs no test run, cheapest first. fmt, file sizes, AC ids,
# workflow shape (actionlint and shellcheck required), test policy, traceability, licences, crate and view-model boundaries, mutation
# scope, notices, clippy (Linux, all features) and Windows clippy (cargo-xwin). About a minute once warm.
[group('check')]
[unix]
precheck:
    #!/usr/bin/env bash
    set -euo pipefail
    start=$SECONDS
    step() {
        local t=$SECONDS
        echo "== precheck: $*" >&2
        "$@" || { echo "precheck: \`$*\` failed (docs/RULES.md)" >&2; exit 1; }
        echo "   $((SECONDS - t)) s" >&2
    }
    step cargo fmt --all -- --check
    step {{ python }} ci/file-size-check.py
    step {{ python }} ci/owned-files-check.py
    step just ac-ids
    step ci/merge-markers.sh
    step env CI_LINT_REQUIRE_ACTIONLINT=1 just ci-lint
    step just test-policy
    step just agent-docs
    step just changes-check
    step just demo-walk
    step just e2e-coverage
    step just ui-coverage
    step just licenses-check
    # The rules only: their 30 s selftest proves the checker itself (`just boundary-check`, CI).
    step ci/boundary-check.sh
    step just vm-boundary
    step just mutants-scope-check
    step just notices-check
    step cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
    step just win-check
    echo "precheck: ok in $((SECONDS - start)) s" >&2

# Every AC id is defined once across docs/acceptance/*.md and docs/ui/ACCEPTANCE.md (ci/ac-ids-check.py, AC-BUILD-28).
[group('check')]
ac-ids:
    {{ python }} ci/ac-ids-check.py --selftest
    {{ python }} ci/ac-ids-check.py

# The next free AC id of an area (`just ac-next RESUME`): one above every id of it here and on every local and
# fetched branch, so parallel agents do not claim the same one.
[group('check')]
ac-next area:
    {{ python }} ci/ac-ids-check.py --next {{ area }}

# Failure classes of the last `runs` ci.yml runs against docs/RULES.md (ci/ci-failures.py): flags a class that came back
# after a green run and that no rule enforces. Needs `gh` signed in; writes nothing.
[group('check')]
ci-failures runs="100" *args:
    {{ python }} ci/ci-failures.py --runs {{ runs }} {{ args }}

# Fast Windows type check from Linux (D17): clippy only, never a distributable build.
[group('check')]
win-check:
    #!/usr/bin/env bash
    set -euo pipefail
    command -v cargo-xwin >/dev/null || { echo "cargo-xwin is missing: just install-tools" >&2; exit 1; }
    cargo xwin clippy --locked --workspace --all-targets --all-features --target x86_64-pc-windows-msvc -- -D warnings

# ---- bindings, notices, release ---------------------------------------------------------------------------------

# Regenerate the committed FFI bindings from the pinned headers (maintainer-only: needs libclang + bindgen-cli).
[group('release')]
bindgen out="crates/ghostty-vt-sys/src":
    ci/bindgen.sh {{ out }}

# Fail when the committed bindings_linux.rs / bindings_windows.rs differ from a fresh `just bindgen` (libclang + bindgen-cli).
[group('release')]
bindings-check:
    BINDGEN_CLI_VERSION={{ BINDGEN_CLI_VERSION }} ci/bindings-check.sh

# Regenerate THIRD-PARTY-NOTICES from Cargo.lock (cargo-about, about.toml + about.hbs).
[group('release')]
notices:
    cargo fetch --locked
    cargo about generate --locked --offline about.hbs -o THIRD-PARTY-NOTICES

# Fail when THIRD-PARTY-NOTICES is not what `just notices` would write (e.g. Cargo.lock changed).
[group('release')]
notices-check:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo fetch --locked
    tmp=$(mktemp)
    trap 'rm -f "$tmp"' EXIT
    cargo about generate --locked --offline about.hbs -o "$tmp"
    if ! diff -u THIRD-PARTY-NOTICES "$tmp"; then
        echo "THIRD-PARTY-NOTICES is stale: run \`just notices\` and commit the result" >&2
        exit 1
    fi

# The size budgets of the shipped programs (ci/size-check.py, AC-BUD-16): of `files`, or of the release build of this tree.
[group('release')]
[unix]
size-check *files:
    #!/usr/bin/env bash
    set -euo pipefail
    files=({{ files }})
    if ((${#files[@]} == 0)); then
        just build-musl
        cargo build --release --locked -p zookeepr-app
        files=(target/x86_64-unknown-linux-musl/release/zookeepr target/release/zookeepr-app)
    fi
    {{ python }} ci/size-check.py "${files[@]}"

# What is pinned and has a newer release, with age and kind: crates, Cargo.lock, toolchain, libraries, fonts, actions,
# CI tools and images (ci/deps-check.py). Changes nothing; needs the network and `gh` signed in.
[group('release')]
deps-check:
    {{ python }} ci/deps-check.py --selftest
    {{ python }} ci/deps-check.py

# Licence texts and hashes: LICENSE + crate licences, licenses/SHA256SUMS, licenses/fonts.toml vs assets/fonts/, allowlists.
[group('release')]
licenses-check:
    {{ python }} ci/licenses-check.py

# Release artifacts (D55, M5.B1): the Linux tarball plus target/dist/linux/zookeepr, and SHA256SUMS, in target/dist/.
[group('release')]
[unix]
dist:
    ci/dist.sh

# Windows side: the zip (the musl core staged at target\stage\linux\zookeepr by `just win`) and SHA256SUMS.
[group('release')]
[windows]
dist:
    just fetch
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File ci/dist-win.ps1

# ---- Windows dev loop (WSL -> native MSVC build, D17) ---------------------------------------------------------

# Check the Windows-side toolchain (cl.exe, Windows SDK + fxc.exe, pwsh 7, cargo/rustc, rustup toolchain, just, git); prints what is missing.
[group('windows')]
win-preflight:
    ci/win.sh preflight

# Free disk: keep only the target/ entries the recipes own (cargo's own dirs, ghostty-vt, e2e, ui-*, stage, perf, dist) and
# delete the rest (mutation trees, ad-hoc target dirs, logs), then every agent clone C:\dev\zk-* (C:\dev\zookeepr stays).
# Run after each mutation run or Windows verification.
[group('windows')]
gc:
    #!/usr/bin/env bash
    set -euo pipefail
    keep=' CACHEDIR.TAG debug release x86_64-unknown-linux-musl x86_64-pc-windows-msvc ghostty-vt e2e e2e-artifacts zk ui-report ui-shots ui-timings stage perf nextest dist '
    for entry in target/* target/.[!.]*; do
        [[ -e $entry ]] || continue
        [[ $keep == *" ${entry#target/} "* ]] || rm -rf -- "$entry"
    done
    if [[ -x /mnt/c/Windows/System32/cmd.exe ]]; then ci/win.sh gc; fi
    du -sh target 2>/dev/null || true
    if [[ -d /mnt/c/dev ]]; then du -sh /mnt/c/dev/* 2>/dev/null || true; fi

# Sync the Windows clone to this revision, build musl `zookeepr` here, build the MSVC app there, launch it with a dev home.
[group('windows')]
win: win-preflight
    ci/win.sh sync
    just build-musl
    ci/win.sh stage-linux
    ci/win.sh build
    ci/win.sh launch

# Windows side only (run by `just win` inside C:\dev\zookeepr): fetch, MSVC release build, stage into %LOCALAPPDATA%\zookeepr-dev\.
# The app gets the test builds' icon (`crates/zookeepr-app/build.rs`).
[group('windows')]
[windows]
build-win $ZOOKEEPR_DEV_ICON="1":
    just fetch
    cargo build --release --locked --target x86_64-pc-windows-msvc -p zookeepr-app -p zookeepr
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File ci/stage-win.ps1

# Windows-only recipe; from WSL use `just win`.
[group('windows')]
[unix]
build-win:
    @echo 'build-win runs on the Windows side (inside C:\dev\zookeepr); from WSL use `just win`' >&2; exit 1

# Windows-side integration suites through the `just win` sync (INT-16 and the Windows parts of INT-03/05/07/11); arguments as `test-int`.
[group('windows')]
win-test-int *args: win-preflight
    ci/win.sh sync
    ci/win.sh run test-int {{ args }}

# Windows-side E2E journeys through the `just win` sync; arguments as `e2e` (E2E-nn, --tier, --seed, --repeat).
[group('windows')]
win-e2e *args: win-preflight
    ci/win.sh sync
    ci/win.sh run e2e {{ args }}

# Import the WSL test distros on the Windows side (ci/wsl/setup.ps1: WSL1 as in CI, --wsl2 for WSL2); --remove
# unregisters them. Names: ZOOKEEPR_TEST_WSL_DISTRO, _SECOND, _NOINTEROP (default zk-e2e-ubuntu, -second, -nointerop).
[group('windows')]
win-wsl-setup *args: win-preflight
    ci/win.sh sync
    ci/win.sh wsl-setup {{ args }}

# The WSL tests through the `just win` sync (`just e2e-wsl` there, with this checkout's `just e2e-build-wsl` staged);
# arguments as `e2e-wsl` (E2E-nn, --wsl2). The distros come from `just win-wsl-setup`.
[group('windows')]
win-e2e-wsl *args: win-preflight
    ci/win.sh sync
    just e2e-build-wsl
    ci/win.sh stage-wsl
    ci/win.sh run e2e-wsl {{ args }}

# The release-time WSL2 run (DECISIONS 2026-12-17, testing/E2E.md §5.3): fresh WSL2 distros and every WSL test with
# its `_wsl2` ones, run on the Windows side detached from WSL (its `wsl --shutdown` step ends this session too);
# `--record` (once WSL is back) turns the result file of HEAD into the note `refs/notes/e2e-wsl2` that release.yml's
# e2e-gate reads for a stable tag (push it with `git push origin refs/notes/e2e-wsl2`).
[group('windows')]
win-e2e-wsl2 *args: win-preflight
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ "{{ args }}" == --record ]]; then exec ci/win.sh wsl2-record; fi
    [[ -z "{{ args }}" ]] || { echo "win-e2e-wsl2 [--record]" >&2; exit 2; }
    [[ -z $(git status --porcelain) ]] || { echo "win-e2e-wsl2 records a commit: commit or stash first" >&2; exit 1; }
    ci/win.sh sync
    just e2e-build-wsl
    ci/win.sh stage-wsl
    ci/win.sh wsl2-run

# ---- mutation testing (D18a, PLAN §Mutation testing) ------------------------------------------------------------

[private]
_mutants-tools:
    #!/usr/bin/env bash
    set -euo pipefail
    export PATH="$HOME/.cargo/bin:$PATH"
    cargo mutants --version | grep -qx 'cargo-mutants {{ CARGO_MUTANTS_VERSION }}' \
      || { echo "cargo-mutants {{ CARGO_MUTANTS_VERSION }} is required: cargo install --locked cargo-mutants@={{ CARGO_MUTANTS_VERSION }}" >&2; exit 1; }
    cargo nextest --version | head -n1 | grep -q '^cargo-nextest {{ NEXTEST_VERSION }}\b' \
      || { echo "cargo-nextest {{ NEXTEST_VERSION }} is required: cargo install --locked cargo-nextest@={{ NEXTEST_VERSION }}" >&2; exit 1; }

# The mutation gate of a pull request, here: the code changed since `base` (committed, staged, unstaged and new files) in the
# modules of ci/mutants-critical.txt. Exit 0 = no missed mutant. Another module: `just mutants-file <path>`.
[group('mutants')]
mutants-diff base="origin/main": _mutants-tools
    #!/usr/bin/env bash
    set -euo pipefail
    ref={{ base }}
    for cand in "$ref" main master HEAD; do
        if git rev-parse --verify --quiet "$cand^{commit}" >/dev/null; then ref=$cand; break; fi
    done
    [[ $ref == {{ base }} ]] || echo "mutants-diff: base {{ base }} not found, using $ref" >&2
    # A scratch index makes new files show up in the diff (the effect of `git add -N .`) without touching yours.
    idx=$(mktemp)
    diff=$(mktemp)
    trap 'rm -f "$idx" "$diff"' EXIT
    cp "$(git rev-parse --git-path index)" "$idx"
    GIT_INDEX_FILE=$idx git add -N .
    GIT_INDEX_FILE=$idx ci/mutants-critical-diff.sh "$(git merge-base "$ref" HEAD)" >"$diff"
    ci/mutants-gate.sh pr "$diff"

# Every mutant of the given files (cargo-mutants' own `--file` adds to the config's globs instead of narrowing them).
[group('mutants')]
mutants-file +paths: _mutants-tools
    ci/mutants-gate.sh pr <(git diff "$(git hash-object -t tree /dev/null)" -- {{ paths }})

# Full local mutation run, --jobs 2; narrow with --shard k/n or --package. Same build settings as
# ci/mutants-gate.sh: incremental rebuilds without debuginfo (the target filter is in .cargo/mutants.toml).
[group('mutants')]
mutants *args: _mutants-tools
    [ -f target/ghostty-vt/x86_64-linux-gnu/lib/libghostty-vt.a ] || just vt-lib x86_64-linux-gnu
    mkdir -p target/mutants-tmp
    TMPDIR="$PWD/target/mutants-tmp" GHOSTTY_VT_LIB_DIR="$PWD/target/ghostty-vt" CARGO_INCREMENTAL=1 CARGO_PROFILE_DEV_DEBUG=0 cargo mutants {{ args }}

# Merge mutants.out* directories, print the caught ratio, write target/mutants-report/report.{md,html}; fails below 90 %.
[group('mutants')]
mutants-report *dirs:
    REPORT_DIR="${REPORT_DIR:-target/mutants-report}" ci/mutants-report.sh {{ dirs }}

# Every #[mutants::skip] / exclude_re needs a `// mutants: <reason>` line; every mutants.toml exclusion a `#` reason.
[group('mutants')]
mutants-skips-check:
    ci/check-mutants-skips.sh

# ci/mutants-scope.toml against `cargo mutants --list-files`: a logic module cannot silently leave the scope.
[group('mutants')]
mutants-scope-check: _mutants-tools
    {{ python }} ci/mutants-scope-check.py

# The `mutants` nextest profile runs only unit + fast_* targets, no testkit in fast_*, suite <= 60 s.
[group('mutants')]
mutants-filter-check: _mutants-tools
    ci/mutants-filter-check.sh

# Selftests of the mutation scripts on canned outcomes and fixtures (ci/tests/mutants_*.sh); no cargo-mutants run.
[group('mutants')]
mutants-selftest:
    #!/usr/bin/env bash
    set -euo pipefail
    {{ python }} ci/mutants-plan.py --selftest
    for t in ci/tests/mutants_*.sh; do
        echo "== $t"
        bash "$t"
    done

# Seeded fixture: an untested function turns the gate red, its tested version green, a hang counts as caught.
[group('mutants')]
mutants-canary: _mutants-tools
    ci/mutants-canary.sh

# ---- CI guards (M0.B6) ------------------------------------------------------------------------------------------

# The D14 crate boundary rules on `cargo tree`, then the self-test that each rule fails on its ci/boundary-fixtures/ violation.
[group('check')]
boundary-check:
    ci/boundary-check.sh
    ci/boundary-check.sh --selftest

# `zookeepr-app`'s view models (`src/vm/`), its client engine (`src/conn/`) and everything they import stay free of GPUI
# and `ui/`: without the `gui` feature neither exists, so the compiler rejects any path to them (ui/TEST-PLAN.md §2.1).
# So do the tests that need no `gui`, which the mutation gate builds that way.
[group('check')]
vm-boundary:
    cargo clippy --locked -p zookeepr-app --no-default-features --lib --tests --profile test -- -D warnings

# Regenerate assets/icons/ from docs/mockups/logo/*.svg (M5.B5; stdlib Python, no rasterizer needed).
[group('release')]
icons:
    {{ python }} ci/icons.py build

# The icon assets exist, are current against the logo SVGs, and have the sizes the packaging expects.
[group('check')]
icons-check:
    {{ python }} ci/icons.py check

# Re-export crates/zookeepr-app/assets/icons/*.svg (the chrome icons, D28 as amended 2026-12-17) from the bundled
# Symbols Nerd Font outlines of the `ui-spec [icons]` codepoints; the unit test that runs here checks them otherwise.
[group('release')]
[unix]
chrome-icons:
    ZOOKEEPR_WRITE_ICONS=1 cargo test --locked -q -p zookeepr-app --no-default-features --lib icons::tests::assets_are_the_spec_glyph_outlines

# Regenerate the README and landing-page assets from the real app: 2x UI harness screenshots, the demo recording (real
# app and core under a private Xvfb, scripted stand-in agents) and the site's WOFF2 fonts. Asset generation only;
# needs Xvfb, ffmpeg, gifsicle, xdotool and cwebp (ci/site-assets.sh lists the packages). `part`: shots, demo, fonts.
[group('site')]
[unix]
site-assets part="all":
    ci/site-assets.sh {{ part }}

# Workflow shape: actions pinned by SHA, no continue-on-error, the ci.yml job set, pins and caches.
[group('check')]
ci-lint:
    {{ python }} ci/ci-lint.py

# Checksum refusal, layout, shortcut AUMID, PATH opt-in, upgrade, uninstall and -Purge, the Installed apps entry and the
# one-line install of dist/install.ps1 (Pester, in Windows PowerShell 5.1 and pwsh 7, scratch profile and HKCU key, the
# execution policy bypassed for that run; takes minutes) or dist/install.sh (a fake release, throwaway HOME) against fake
# releases: dist/tests/install_ps1.Tests.ps1 and install_sh.sh, AC-PKG-07 … 15, 25, 27, 28.
[group('check')]
[unix]
installers-check:
    dist/tests/install_sh.sh

[group('check')]
[windows]
installers-check:
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -Command '$r = Invoke-Pester -Path dist/tests/install_ps1.Tests.ps1 -PassThru; if ($r.FailedCount -gt 0 -or $r.PassedCount -eq 0) { exit 1 }'

# ---- performance (M1.X2) ----------------------------------------------------------------------------------------

# Release run of the `#[ignore]` M1 budget rows (tests/perf_m1/): writes the Linux or (on Windows) the Windows block of
# docs/perf.md, fails over budget. Windows: set ZOOKEEPR_PERF_WARP_APP to a WARP build of the app for the WARP rows.
[group('test')]
perf *args:
    #!/usr/bin/env bash
    set -euo pipefail
    out=target/perf/bin
    mkdir -p "$out"
    put() { cp -f "$1" "$out/$2.tmp" && mv -f "$out/$2.tmp" "$out/$2"; }
    if [[ ${OS:-} == Windows_NT ]]; then
        cargo build --release --locked -p zookeepr -p zookeepr-app -p zookeepr-testkit --bins
        for bin in zookeepr zookeepr-app zk-test-block zk-emit; do put "target/release/$bin.exe" "$bin.exe"; done
        # The sidecars the build put beside the binaries: ghostty-vt.dll and the bundled ConPTY (conpty\).
        for dll in target/release/*.dll; do cp -f "$dll" "$out/"; done
        rm -rf "$out/conpty" && cp -rf target/release/conpty "$out/"
        # The WSL rows (ZOOKEEPR_PERF_WSL_DISTRO) pipe the musl core `just perf-win` staged into the distro.
        if [[ -f target/stage/linux/zookeepr ]]; then mkdir -p "$out/linux" && put target/stage/linux/zookeepr linux/zookeepr; fi
        # cargo runs its children in a kill-on-close job that forbids breakaway, where a persistent core refuses to
        # start (D10, `breakaway_denied`): the test binary runs outside cargo, with the build's DLLs on PATH.
        # The test's own artifact: the testkit's helper binaries built alongside report executables too.
        exe=$(cargo test --release --locked -p zookeepr-testkit --test perf_m1 --no-run --message-format=json \
            | grep -F '"kind":["test"]' | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -n1)
        [[ -n $exe ]] || { echo "perf: cargo reported no perf_m1 test binary" >&2; exit 1; }
        # Started from Git bash (`just perf-budget`), PWD arrives as `C:/…`, whose colon would split PATH.
        root=$(cygpath -u "$PWD")
        ZOOKEEPR_TEST_BIN_DIR=$(cygpath -w "$root/$out") PATH="$root/target/release:$PATH" \
            ZOOKEEPR_PERF_BUILD="release; x86_64-pc-windows-msvc, +crt-static; bundled ConPTY $CONPTY_VERSION" \
            "$(cygpath -u "${exe//\\\\/\\}")" --ignored --nocapture {{ args }}
    else
        just build-musl
        cargo build --release --locked -p zookeepr-app
        cargo build --release --locked -p zookeepr-testkit --bins
        put target/x86_64-unknown-linux-musl/release/zookeepr zookeepr
        for bin in zookeepr-app zk-test-block zk-emit zk-fake-harness; do put "target/release/$bin" "$bin"; done
        ZOOKEEPR_TEST_BIN_DIR="$PWD/$out" ZOOKEEPR_PERF_BUILD="release; zookeepr static musl (zig cc)" \
            cargo test --release --locked -p zookeepr-testkit --test perf_m1 -- --ignored --nocapture {{ args }}
    fi

# M5.X5: every row of PLAN's budget table on the release build, written to docs/perf/<date>-<linux|windows>.md and
# committed per release. The code-property rows (timers, frames: debug test builds on fake time) run first; then
# `just perf` with PLAN's statistics (3 × 60 s idle windows, 60 s memory settle, max of 5 runs, 30 latency samples)
# adds the rest of the table. Fails on a failed row; `human-pending` rows need other hardware or hands. Windows: run
# it there (`ci/win.sh run --on-my-desktop perf-budget`: its windows must be drawn); ZOOKEEPR_PERF_WSL_DISTRO and ZOOKEEPR_PERF_WARP_APP as for `just perf`.
[group('test')]
perf-budget *args:
    #!/usr/bin/env bash
    set -euo pipefail
    os=linux
    [[ ${OS:-} == Windows_NT ]] && os=windows
    mkdir -p target/perf docs/perf
    report=$PWD/docs/perf/$(date -u +%F)-$os.md
    code=$PWD/target/perf/code-rows.tsv
    if [[ $os == windows ]]; then report=$(cygpath -w "$report"); code=$(cygpath -w "$code"); fi
    : > target/perf/code-rows.tsv
    # prop IDS METRIC BUDGET LOG TEST…: one code-property row, PASS when LOG shows every TEST (a name prefix) `ok`.
    prop() {
        local ids=$1 metric=$2 budget=$3 log=$4 verdict=PASS t
        shift 4
        for t in "$@"; do
            grep -Eq "^test ([^ ]*::)?$t[^ ]* \.\.\. ok$" "$log" || verdict=FAIL
            ! grep -Eq "^test ([^ ]*::)?$t[^ ]* \.\.\. FAILED$" "$log" || verdict=FAIL
        done
        printf '%s\t%s\t%s\t%s\t%s (%s)\n' "$ids" "$verdict" "$metric" "$budget" "$*" "$log" >> target/perf/code-rows.tsv
    }
    ui=(ac_perf_01_ ac_perf_05_ perf_app_fixture_idle_quiescent perf_tray_only_zero_windows ac_usage_08_
        ac_perf_02_ ac_perf_03_ ac_perf_04_ ac_stat_05_ ac_stat_06_)
    just ui-test "${ui[@]}" > target/perf/code-ui.log 2>&1 || true
    cargo test --locked -p zookeepr --lib shells_first_then_two_agents_gated > target/perf/code-resume.log 2>&1 || true
    prop AC-BUD-01 "App: no timer or animation frame while idle, unfocused or tray-only" "0" target/perf/code-ui.log \
        "${ui[@]:0:4}"
    prop AC-BUD-03 "App: usage countdowns arm no timer while unfocused, catch up on focus" "0 timers unfocused" \
        target/perf/code-ui.log ac_usage_08_
    prop "AC-PERF-02, AC-PERF-03, AC-PERF-04" "Working indicator: turns only while shown, no redraw or app timer" \
        "≤ 60 presents/s, 0 timers, static under reduced motion" target/perf/code-ui.log "${ui[@]:5}"
    prop AC-BUD-17 "Auto-resume: at most 2 agent spawns in flight (scheduler)" "≤ 2" target/perf/code-resume.log \
        shells_first_then_two_agents_gated
    ZOOKEEPR_PERF_REPORT=$report ZOOKEEPR_PERF_CODE_ROWS=$code \
        ZOOKEEPR_PERF_IDLE_S=${ZOOKEEPR_PERF_IDLE_S:-60} ZOOKEEPR_PERF_SETTLE_S=${ZOOKEEPR_PERF_SETTLE_S:-60} \
        ZOOKEEPR_PERF_RUNS=${ZOOKEEPR_PERF_RUNS:-5} ZOOKEEPR_PERF_SAMPLES=${ZOOKEEPR_PERF_SAMPLES:-30} \
        just perf {{ args }}

# The Windows rows of `just perf` through the `just win` sync (run from WSL; the Windows clone's docs/perf.md gets the
# block: copy it back). ZOOKEEPR_PERF_WSL_DISTRO (a throwaway distro) and ZOOKEEPR_PERF_WARP_APP add those rows.
[group('windows')]
perf-win *args: win-preflight
    ci/win.sh sync
    just build-musl
    ci/win.sh stage-linux
    ci/win.sh run --on-my-desktop perf {{ args }}
