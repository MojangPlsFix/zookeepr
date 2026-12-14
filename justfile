# zookeepr developer recipes (ROADMAP M0.B4, M0.B10; PLAN §Build, CI, packaging, dev setup).
# Linux/WSL recipes run under bash; the few Windows-side recipes (`fetch`, `build-win`) run under PowerShell.
# Recipes whose implementation lands with a later ROADMAP task fail with `available from <task>`.

set shell := ["bash", "-euo", "pipefail", "-c"]
set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# ---- pins ---------------------------------------------------------------------------------------------------
# libghostty-vt 1.1.0: release.files.ghostty.org/libghostty-vt/<v>/ (hashes are the SHA256SUMS lines, re-computed).
export GHOSTTY_VT_VERSION := "1.1.0"
export GHOSTTY_VT_URL_BASE := "https://release.files.ghostty.org/libghostty-vt/1.1.0"
export GHOSTTY_VT_SRC_SHA256 := "e6bc7f1299b57c74c61fbf8d8a05cc102974d0a848731dae568bb7a362eee570"
export GHOSTTY_VT_DEPS_SHA256 := "a4165a3ad16193a0740eb77d1b1379d43cfd90f42d42a89bf74ce21794eb5ac8"
export GHOSTTY_VT_WIN_SHA256 := "60682358c929102311e06f73581359bbf2f14deeb6aa146ceb56d013755a2d7c"
# Microsoft.Windows.Console.ConPTY: the GitHub release asset Herdr pins (the nuget.org copy is the same payload with a
# different signed container, so its nupkg hash differs). The two files we ship are pinned on their own as well.
export CONPTY_VERSION := "1.24.260710001"
export CONPTY_URL := "https://github.com/microsoft/terminal/releases/download/v1.24.11911.0/Microsoft.Windows.Console.ConPTY.1.24.260710001.nupkg"
export CONPTY_NUPKG_SHA256 := "9382ad7becb7e4d84e300578d8e4f4df28f43d979d9055d978c42913c47e0e9d"
export CONPTY_DLL_SHA256 := "39fba2713e2495117b1591ae8c32a3b904bea7aa66069cf7815e2844c76d75d8"
export CONPTY_OPENCONSOLE_SHA256 := "b7fd936c2668b87b9ecf7b3366dc6568afc1c6f981874cba3e955a1c35cf8160"
# Cargo tools installed with `just install-tools` (M0.B10).
CARGO_MUTANTS_VERSION := "27.1.0"
NEXTEST_VERSION := "0.9.152"
BINDGEN_CLI_VERSION := "0.73.2"
# Unit + `fast_*` selection; the same expression as profile `mutants` in .config/nextest.toml (see the note there).
UNIT_FILTER := "kind(lib) | kind(bin) | (kind(test) & binary(/^(fast_|zookeepr)/))"
# cargo-mutants floor for its per-mutant test timeout, seconds (PLAN §Mutation testing).
export CARGO_MUTANTS_MINIMUM_TEST_TIMEOUT := "10"

# ---- Windows dev loop (D17): absolute paths, `appendWindowsPath` may be off ------------------------------------
export WIN_CMD := "/mnt/c/Windows/System32/cmd.exe"
export WIN_POWERSHELL := "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe"
export WIN_CLONE := 'C:\dev\zookeepr'
export WIN_BARE := 'C:\dev\zookeepr.git'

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

# Install the pinned cargo tools (nextest, mutants) and the unpinned helpers (deny, about, xwin, bindgen-cli).
[group('setup')]
install-tools:
    cargo install --locked cargo-nextest@={{ NEXTEST_VERSION }} cargo-mutants@={{ CARGO_MUTANTS_VERSION }}
    cargo install --locked cargo-deny cargo-about cargo-xwin bindgen-cli@={{ BINDGEN_CLI_VERSION }}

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
    CC_x86_64_unknown_linux_musl="zig cc -target x86_64-linux-musl" cargo build --release --locked --target x86_64-unknown-linux-musl -p zookeepr {{ args }}

# Run zookeepr-app under WSLg with an isolated dev home (never your real one).
[group('run')]
dev *args:
    mkdir -p .dev-home
    ZOOKEEPR_HOME="$PWD/.dev-home" cargo run -p zookeepr-app -- {{ args }}

# Same as `dev`, forced onto llvmpipe (software GL, no Vulkan): the "potato" run.
[group('run')]
wslg-soft *args:
    mkdir -p .dev-home
    ZOOKEEPR_HOME="$PWD/.dev-home" LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE='*' cargo run -p zookeepr-app -- {{ args }}

# Whole workspace under nextest, plus doctests (nextest does not run them). Zero tests is not an error until M1 adds some.
[group('test')]
test *args:
    cargo nextest run --locked --workspace --no-tests=pass {{ args }}
    cargo test --locked --workspace --doc

# Unit tests and `fast_*` targets, the tier mutation testing runs (E2E.md §6).
[group('test')]
test-unit crate="":
    cargo nextest run --locked --profile default --no-tests=pass -E '{{ UNIT_FILTER }}' {{ if crate == "" { "--workspace" } else { "-p " + crate } }}

# Integration suites against real PTYs, sockets and git (INT-nn / area / nextest filter).
[group('test')]
test-int *args:
    @echo 'available from M1.X7 (zookeepr-testkit and the integration suites)'; exit 1

# E2E journeys (E2E-nn, --tier fast|full, --seed, --repeat, --partition).
[group('test')]
e2e *args:
    @echo 'available from M1.X7 (zookeepr-testkit; journeys land with M1.X9)'; exit 1

# Build the binaries under test into target/e2e/bin/.
[group('test')]
e2e-build:
    @echo 'available from M1.X7 (zookeepr-testkit)'; exit 1

# E2E journeys on the real Windows + WSL topology (syncs the Windows clone like `just win`).
[group('test')]
e2e-wsl *args:
    @echo 'available from M3.B2 (WSL e2e job and distro provisioning)'; exit 1

# Pixel/UI suite (ui-test feature of zookeepr-app).
[group('ui')]
ui-test *args:
    @echo 'available from M1.U0 (UI test harness)'; exit 1

# Render UI scenarios to target/ui-shots/ without asserting.
[group('ui')]
ui-shots *args:
    @echo 'available from M1.U0 (UI test harness)'; exit 1

# Run ui-test with the report on: target/ui-report/index.html (mockup ↔ render ↔ diff).
[group('ui')]
ui-report *args:
    @echo 'available from M1.U0 (UI test harness)'; exit 1

# Write candidate goldens to tests/ui/golden/pending/<platform>/ (approval is the user's, never an agent's).
[group('ui')]
ui-golden-update *args:
    @echo 'available from M1.U0 (UI test harness)'; exit 1

# Format check, clippy with warnings denied, cargo-deny.
[group('check')]
lint:
    cargo fmt --all -- --check
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo deny check

# Format the workspace.
[group('check')]
fmt:
    cargo fmt --all

# Fast Windows type check from Linux (D17): clippy only, never a distributable build.
[group('check')]
win-check:
    #!/usr/bin/env bash
    set -euo pipefail
    command -v cargo-xwin >/dev/null || { echo "cargo-xwin is missing: just install-tools" >&2; exit 1; }
    cargo xwin clippy --locked --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings

# ---- bindings, notices, release ---------------------------------------------------------------------------------

# Regenerate the committed FFI bindings from the pinned headers (maintainer-only: needs libclang + bindgen-cli).
[group('release')]
bindgen out="crates/ghostty-vt-sys/src":
    ci/bindgen.sh {{ out }}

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

# Release artifacts: Linux tarball, Windows zip, SHA256SUMS (D55).
[group('release')]
dist *args:
    @echo 'available from M5.B1 (release.yml and the packaging it drives)'; exit 1

# ---- Windows dev loop (WSL -> native MSVC build, D17) ---------------------------------------------------------

# Check the Windows-side toolchain (cl.exe, Windows SDK + fxc.exe, pwsh 7, cargo/rustc, rustup toolchain, just, git); prints what is missing.
[group('windows')]
win-preflight:
    ci/win.sh preflight

# Sync the Windows clone to this revision, build musl `zookeepr` here, build the MSVC app there, launch it with a dev home.
[group('windows')]
win: win-preflight
    ci/win.sh sync
    just build-musl
    ci/win.sh stage-linux
    ci/win.sh build
    ci/win.sh launch

# Windows side only (run by `just win` inside C:\dev\zookeepr): fetch, MSVC release build, stage into %LOCALAPPDATA%\zookeepr-dev\.
[group('windows')]
[windows]
build-win:
    just fetch
    cargo build --release --locked --target x86_64-pc-windows-msvc -p zookeepr-app -p zookeepr
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File ci/stage-win.ps1

# Windows-only recipe; from WSL use `just win`.
[group('windows')]
[unix]
build-win:
    @echo 'build-win runs on the Windows side (inside C:\dev\zookeepr); from WSL use `just win`' >&2; exit 1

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

# The self-check: mutate only the code changed since `base` (committed, staged, unstaged and new files). Exit 0 = no missed mutant.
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
    GIT_INDEX_FILE=$idx git diff "$(git merge-base "$ref" HEAD)" >"$diff"
    ci/mutants-gate.sh pr "$diff"

# Full local mutation run, --jobs 2; narrow with --shard k/n, --file, --package.
[group('mutants')]
mutants *args: _mutants-tools
    [ -f target/ghostty-vt/x86_64-linux-gnu/lib/libghostty-vt.a ] || just vt-lib x86_64-linux-gnu
    mkdir -p target/mutants-tmp
    TMPDIR="$PWD/target/mutants-tmp" GHOSTTY_VT_LIB_DIR="$PWD/target/ghostty-vt" cargo mutants {{ args }}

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
    python3 ci/mutants-scope-check.py

# The `mutants` nextest profile runs only unit + fast_* targets, no testkit in fast_*, suite <= 60 s.
[group('mutants')]
mutants-filter-check: _mutants-tools
    ci/mutants-filter-check.sh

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

# Workflow shape: actions pinned by SHA, continue-on-error only on the documented windows job, the ci.yml job set, pins and caches.
[group('check')]
ci-lint:
    python3 ci/ci-lint.py
