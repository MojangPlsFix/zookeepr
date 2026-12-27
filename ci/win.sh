#!/usr/bin/env bash
# WSL -> native Windows dev loop (D17, PLAN §Windows build). Subcommands, driven by `just win`:
#   preflight     check the Windows-side toolchain and print what is missing
#   sync          make the Windows clone C:\dev\zookeepr equal to this WSL revision (a temp commit for dirty trees)
#   stage-linux   copy the musl `zookeepr` to C:\dev\zookeepr\target\stage\linux\zookeepr
#   build         run `just build-win` inside the Windows clone
#   launch [-Network]   start the staged app with a dev ZOOKEEPR_HOME that may use the real home (harnesses, hooks), without
#                 the variables of a zookeepr terminal it is run in (ci/dev-launch.ps1)
#   run [--on-my-desktop] RECIPE…   `just fetch`, then `just RECIPE…` inside the Windows clone (`just win-test-int`,
#                 `just win-e2e`), on a desktop nobody sees (ci/win-desktop.ps1) unless told otherwise. Before that it
#                 deletes the clone's old builds, and all of them above 40 GB (ci/target-prune.py)
#   wsl-setup [--wsl2|--remove]   import (or unregister) the WSL test distros with ci/wsl/setup.ps1 (testing/E2E.md §5.3)
#   stage-wsl     copy target/e2e/bin/linux/ (`just e2e-build-wsl`) into the Windows clone's target/e2e/bin/linux/
#   wsl2-run      start ci/wsl/run-wsl2.ps1 detached from WSL (it survives `wsl --shutdown`) and follow its log
#   wsl2-record   turn the clone's target/e2e-wsl2/<HEAD>.json into the note refs/notes/e2e-wsl2 of HEAD
# Windows programs are called by absolute path (`appendWindowsPath` may be off) from /mnt/c, so cmd.exe never sees a
# \\wsl$ working directory. Env from the justfile: WIN_CMD, WIN_POWERSHELL, WIN_CLONE, WIN_BARE.
set -euo pipefail
cd "$(dirname "$0")/.."

: "${WIN_CMD:=/mnt/c/Windows/System32/cmd.exe}"
: "${WIN_POWERSHELL:=/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe}"
: "${WIN_CLONE:=C:\\dev\\zookeepr}"
: "${WIN_BARE:=C:\\dev\\zookeepr.git}"
for exe in "$WIN_CMD" "$WIN_POWERSHELL"; do
    [[ -x $exe ]] || { echo "win: $exe not found (is Windows interop enabled in this WSL?)" >&2; exit 1; }
done
clone_wsl=$(wslpath -u "$WIN_CLONE")
bare_wsl=$(wslpath -u "$WIN_BARE")

# A WSL session started before rustup/just were installed has a stale Windows PATH, so the standard per-user install
# directories (rustup, winget links) are put in front of it.
# Git for Windows' bash and cygpath run the justfile's shebang recipes, as on the GitHub runner.
win_path='%USERPROFILE%\.cargo\bin;%LOCALAPPDATA%\Microsoft\WinGet\Links;%ProgramFiles%\Git\bin;%ProgramFiles%\Git\usr\bin'

# cmd ARGS…: run a Windows command line through cmd.exe, output with CRs stripped.
# Without the PSModulePath of a PowerShell 7 that started this terminal's app: Windows PowerShell finds none of its own
# modules behind it (Get-FileHash, Pester).
cmd_env="set PATH=$win_path;%PATH%&& set PSModulePath=&&"
cmd() { (cd /mnt/c && "$WIN_CMD" /d /c "$cmd_env $*" 2>&1) | tr -d '\r'; }

# ps SCRIPT: run PowerShell source through -EncodedCommand (no quoting trouble across the WSL boundary).
ps() {
    local b64
    # Its own modules, not those of a PowerShell 7 that started this terminal's app (as in `cmd`).
    b64=$(printf '%s' "\$env:PSModulePath = [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine')
$1" | iconv -f UTF-8 -t UTF-16LE | base64 -w0)
    (cd /mnt/c && "$WIN_POWERSHELL" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand "$b64" 2>&1) | tr -d '\r'
}

preflight() {
    local missing=() out want
    want=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)
    [[ -n $want ]] || { echo "win: cannot read the channel from rust-toolchain.toml" >&2; exit 1; }

    for spec in "cargo|Rustlang.Rustup" "rustc|Rustlang.Rustup" "rustup|Rustlang.Rustup" "just|Casey.Just" "git|Git.Git"; do
        tool=${spec%%|*}
        if out=$(cmd "$tool" --version | head -n1) && [[ -n $out ]]; then
            printf 'ok       %-8s %s\n' "$tool" "$out"
        else
            printf 'MISSING  %-8s not found on the Windows PATH\n' "$tool"
            missing+=("$tool: winget install ${spec#*|}")
        fi
    done

    # The int/e2e recipes run under nextest and are bash-shebang recipes (Git for Windows' bash + cygpath).
    if out=$(cmd cargo nextest --version | head -n1) && [[ $out == cargo-nextest* ]]; then
        printf 'ok       %-8s %s\n' nextest "$out"
    else
        printf 'MISSING  %-8s cargo-nextest\n' nextest
        missing+=("nextest: download https://get.nexte.st/latest/windows and unpack into %USERPROFILE%\\.cargo\\bin")
    fi
    if out=$(cmd cygpath --version | head -n1) && [[ -n $out ]]; then
        printf 'ok       %-8s %s\n' cygpath "$out"
    else
        printf 'MISSING  %-8s Git for Windows usr\\bin (bash, cygpath)\n' cygpath
        missing+=("cygpath: install Git for Windows (winget install Git.Git)")
    fi

    if out=$(cmd rustup toolchain list) && grep -q "^$want-x86_64-pc-windows-msvc" <<<"$out"; then
        printf 'ok       %-8s %s-x86_64-pc-windows-msvc\n' toolchain "$want"
    else
        printf 'MISSING  %-8s %s-x86_64-pc-windows-msvc\n' toolchain "$want"
        missing+=("rust toolchain: rustup toolchain install $want-x86_64-pc-windows-msvc (on Windows)")
    fi

    if out=$(cmd pwsh --version | head -n1) && [[ $out =~ ^PowerShell\ ([0-9]+) ]] && ((BASH_REMATCH[1] >= 7)); then
        printf 'ok       %-8s %s\n' pwsh "$out"
    else
        printf 'MISSING  %-8s PowerShell 7 (pwsh) not found: install.ps1 tests need it\n' pwsh
        missing+=("pwsh: winget install Microsoft.PowerShell")
    fi

    # Visual Studio Build Tools (cl.exe) and the Windows SDK (fxc.exe for GPUI's D3D11 shaders).
    local probe vs="" cl="" sdk="" fxc="" line
    probe=$(ps '
$ErrorActionPreference = "SilentlyContinue"
$pf86 = ${env:ProgramFiles(x86)}
$vswhere = Join-Path $pf86 "Microsoft Visual Studio\Installer\vswhere.exe"
$vs = ""; $cl = ""
if (Test-Path $vswhere) {
    $vs = & $vswhere -latest -products "*" -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1
    if ($vs) {
        $cl = Get-ChildItem (Join-Path $vs "VC\Tools\MSVC") -Directory | Sort-Object Name -Descending |
            ForEach-Object { Join-Path $_.FullName "bin\Hostx64\x64\cl.exe" } | Where-Object { Test-Path $_ } | Select-Object -First 1
    }
}
$root = (Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots").KitsRoot10
if (-not $root) { $root = (Get-ItemProperty "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots").KitsRoot10 }
if (-not $root) { $root = Join-Path $pf86 "Windows Kits\10\" }
$sdk = ""; $fxc = ""
if (Test-Path (Join-Path $root "bin")) {
    $best = Get-ChildItem (Join-Path $root "bin") -Directory | Where-Object { $_.Name -match "^10\." } |
        Where-Object { (Test-Path (Join-Path $_.FullName "x64\fxc.exe")) -and (Test-Path (Join-Path $root ("Lib\" + $_.Name + "\um\x64\kernel32.lib"))) } |
        Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
    if ($best) { $sdk = $best.Name; $fxc = Join-Path $best.FullName "x64\fxc.exe" }
}
"vs=$vs"; "cl=$cl"; "sdk=$sdk"; "fxc=$fxc"
')
    while IFS= read -r line; do
        case $line in
        vs=*) vs=${line#vs=} ;;
        cl=*) cl=${line#cl=} ;;
        sdk=*) sdk=${line#sdk=} ;;
        fxc=*) fxc=${line#fxc=} ;;
        esac
    done <<<"$probe"
    if [[ -n $cl ]]; then printf 'ok       %-8s %s\n' cl.exe "$cl"; else
        printf 'MISSING  %-8s MSVC tools (Visual Studio 2026 Build Tools 18.x, "Desktop development with C++")\n' cl.exe
        missing+=('cl.exe: winget install Microsoft.VisualStudio.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --add Microsoft.VisualStudio.Component.Windows11SDK.26100 --includeRecommended"')
    fi
    if [[ -n $sdk ]]; then printf 'ok       %-8s %s\n' 'win-sdk' "$sdk"; else
        printf 'MISSING  %-8s Windows 10/11 SDK (with the x64 libraries)\n' 'win-sdk'
        missing+=("Windows SDK: add Microsoft.VisualStudio.Component.Windows11SDK.26100 to the Visual Studio 2026 Build Tools install")
    fi
    if [[ -n $fxc ]]; then printf 'ok       %-8s %s\n' fxc.exe "$fxc"; else
        printf 'MISSING  %-8s part of the Windows SDK (GPUI D3D11 shaders)\n' fxc.exe
        missing+=("fxc.exe: comes with the Windows SDK component")
    fi

    if ((${#missing[@]})); then
        echo
        echo "win-preflight: ${#missing[@]} problem(s):"
        printf '  - %s\n' "${missing[@]}"
        return 1
    fi
    echo "win-preflight: ok"
}

sync() {
    mkdir -p "$(dirname "$bare_wsl")"
    # The bare relay must use this repository's hash algorithm (the repo is SHA-256).
    local format
    format=$(git rev-parse --show-object-format)
    if [[ -d $bare_wsl && $(git -C "$bare_wsl" rev-parse --show-object-format) != "$format" ]]; then
        rm -rf "$bare_wsl" "$clone_wsl"
    fi
    [[ -d $bare_wsl ]] || git init --bare -q --object-format="$format" "$bare_wsl"
    local sha ref kind
    if [[ -n $(git status --porcelain) ]]; then
        # Uncommitted work travels as a temporary commit on wip/win-sync, built from a scratch index so neither
        # your index nor your branch moves.
        local idx tree
        idx=$(mktemp)
        cp "$(git rev-parse --git-path index)" "$idx"
        tree=$(GIT_INDEX_FILE=$idx bash -c 'git add -A && git write-tree')
        rm -f "$idx"
        sha=$(git commit-tree "$tree" -p HEAD -m "wip: win-sync of uncommitted changes")
        ref=refs/heads/wip/win-sync
        kind=wip
    else
        sha=$(git rev-parse HEAD)
        ref=refs/heads/wsl-head
        kind=clean
    fi
    # This local relay moves a source snapshot to the Windows checker; it does not publish a branch.
    SKIP_ZK_HOOKS=1 git push --quiet --force "$bare_wsl" "$sha:$ref"
    if [[ ! -d $clone_wsl/.git ]]; then
        cmd git -c core.autocrlf=false clone --quiet --no-checkout "$WIN_BARE" "$WIN_CLONE"
    fi
    # LF everywhere: rustfmt and the shell scripts must see what WSL sees.
    cmd git -C "$WIN_CLONE" config core.autocrlf false
    cmd git -C "$WIN_CLONE" fetch --quiet --force origin "+$ref:refs/remotes/origin/${ref#refs/heads/}"
    cmd git -C "$WIN_CLONE" checkout --quiet --force --detach "$sha"
    echo "win-sync: $WIN_CLONE is at ${sha:0:12} ($kind)"
}

stage_linux() {
    local bin=target/x86_64-unknown-linux-musl/release/zookeepr
    [[ -x $bin ]] || { echo "win: $bin is missing: run \`just build-musl\`" >&2; exit 1; }
    mkdir -p "$clone_wsl/target/stage/linux"
    cp -f "$bin" "$clone_wsl/target/stage/linux/zookeepr"
    echo "win: staged linux/zookeepr into $WIN_CLONE\\target\\stage\\linux"
}

build() {
    cmd "cd /d $WIN_CLONE && just build-win"
}

# The WSL test distros: ZOOKEEPR_TEST_WSL_DISTRO, _SECOND, _NOINTEROP (as `just e2e-wsl`), with their setup variant.
wsl_distros() {
    printf '%s default\n%s default\n%s nointerop\n' "${ZOOKEEPR_TEST_WSL_DISTRO:-zk-e2e-ubuntu}" \
        "${ZOOKEEPR_TEST_WSL_SECOND:-zk-e2e-second}" "${ZOOKEEPR_TEST_WSL_NOINTEROP:-zk-e2e-nointerop}"
}

# `set NAME=value&&` for each ZOOKEEPR_TEST_WSL_* variable of this shell (cmd.exe does not see the WSL env).
wsl_env() {
    local name
    for name in ZOOKEEPR_TEST_WSL_DISTRO ZOOKEEPR_TEST_WSL_SECOND ZOOKEEPR_TEST_WSL_NOINTEROP ZOOKEEPR_TEST_UI_BACKEND; do
        [[ -z ${!name:-} ]] || printf 'set %s=%s&& ' "$name" "${!name}"
    done
}

run() {
    local own=1 line
    [[ ${1:-} != --on-my-desktop ]] || { own=""; shift; }
    line="cd /d $WIN_CLONE && python ci\\target-prune.py --limit 40 && $(wsl_env)just fetch && $(wsl_env)just $*"
    if [[ -z $own ]]; then cmd "$line"; return; fi
    line="$cmd_env $line"
    ps "& { $(<ci/win-desktop.ps1) } -Command '${line//\'/\'\'}'"
}

wsl_setup() {
    local version=1 remove="" name variant
    case ${1:-} in
    "") ;;
    --wsl2) version=2 ;;
    --remove) remove=" -Remove" ;;
    *) echo "win: wsl-setup [--wsl2|--remove]" >&2; exit 64 ;;
    esac
    while read -r name variant; do
        ps "\$ErrorActionPreference = 'Stop'
& '$WIN_CLONE\\ci\\wsl\\setup.ps1' -Name '$name' -Version $version -Variant '$variant' -Root '$WIN_CLONE-wsl'$remove" </dev/null
    done < <(wsl_distros)
}

stage_wsl() {
    local dir=target/e2e/bin/linux
    [[ -f $dir/zookeepr ]] || { echo "win: $dir is missing: run \`just e2e-build-wsl\`" >&2; exit 1; }
    mkdir -p "$clone_wsl/target/e2e/bin/linux"
    cp -f "$dir"/* "$clone_wsl/target/e2e/bin/linux/"
    echo "win: staged $dir into $WIN_CLONE\\target\\e2e\\bin\\linux"
}

wsl2_run() {
    local sha out log
    sha=$(git rev-parse HEAD)
    out="$clone_wsl/target/e2e-wsl2"
    log="$out/$sha.log"
    mkdir -p "$out"
    rm -f "$log" "$out/$sha.json"
    # Win32_Process.Create starts the run outside every job and console of this WSL session, so it carries on when
    # its `wsl --shutdown` step stops this distro.
    ps "\$ErrorActionPreference = 'Stop'
\$pwsh = Join-Path \$env:ProgramFiles 'PowerShell\\7\\pwsh.exe'
\$cmd = \"\`\"\$pwsh\`\" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \`\"$WIN_CLONE\\ci\\wsl\\run-wsl2.ps1\`\" -Clone \`\"$WIN_CLONE\`\" -Commit $sha\"
\$hidden = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ ShowWindow = [uint16]0 }
\$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = \$cmd; CurrentDirectory = '$WIN_CLONE'; ProcessStartupInformation = \$hidden }
if (\$r.ReturnValue -ne 0) { throw \"Win32_Process.Create returned \$(\$r.ReturnValue)\" }
\"win: WSL2 run started (pid \$(\$r.ProcessId)); log $WIN_CLONE\\target\\e2e-wsl2\\$sha.log\""
    echo "win: following the log; if this session ends at the wsl --shutdown step, the run goes on: afterwards run \`just win-e2e-wsl2 --record\`"
    for _ in $(seq 1 600); do [[ -f $log ]] && break; sleep 0.1; done
    tail -n +1 -f "$log" --pid=$$ &
    local tailer=$!
    while [[ ! -f $out/$sha.json ]]; do sleep 5; done
    kill "$tailer" 2>/dev/null || true
    cat "$out/$sha.json"
    wsl2_record
}

wsl2_record() {
    local sha file
    sha=$(git rev-parse HEAD)
    file="$clone_wsl/target/e2e-wsl2/$sha.json"
    [[ -f $file ]] || { echo "win: no WSL2 result for $sha ($file): run \`just win-e2e-wsl2\`" >&2; exit 1; }
    git notes --ref=e2e-wsl2 add -f -F "$file" "$sha"
    echo "win: recorded $(tr -d '\r' <"$file" | python3 -c 'import json,sys; print(json.load(sys.stdin)["result"])') for ${sha:0:12} in refs/notes/e2e-wsl2; push it: git push origin refs/notes/e2e-wsl2"
}

# The dev app is the real test install of the user: its cores find the real harnesses, and what the user sets up on
# its Agents page goes into the real harness config dirs (Windows and WSL), User decisions 2026-12-22. The script travels as source, so the
# Windows clone need not be synced.
launch() {
    ps "& { $(<ci/dev-launch.ps1) } $*"
}

# gc: delete every entry under C:\dev that starts with zk- (agent clones, their bare repos, logs, scratch). The shared
# clone and bare repo (WIN_CLONE, WIN_BARE) stay, and so do the clones of agent slots still in use (ci/agent.sh:
# C:\dev\zk-<slot> while ../zk-wt/<slot> exists); each clone's target dir is tens of GB.
gc() {
    local root entry slot slots
    root=$(dirname "$clone_wsl")
    # The slots sit beside the main checkout, also when gc runs from inside a slot's worktree.
    slots=$(dirname "$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")")/zk-wt
    for entry in "$root"/zk-*; do
        [[ -e $entry ]] || continue
        [[ $entry == "$clone_wsl" || $entry == "$bare_wsl" ]] && continue
        slot=${entry##*/zk-}; slot=${slot%.git}
        [[ -d $slots/$slot ]] && continue
        echo "win gc: removing $(wslpath -w "$entry")"
        rm -rf -- "$entry"
    done
}

case ${1:-} in
preflight) preflight ;;
gc) gc ;;
sync) sync ;;
stage-linux) stage_linux ;;
build) build ;;
launch) shift; launch "$@" ;;
run) shift; run "$@" ;;
wsl-setup) shift; wsl_setup "$@" ;;
stage-wsl) stage_wsl ;;
wsl2-run) wsl2_run ;;
wsl2-record) wsl2_record ;;
*) echo "usage: $0 preflight|gc|sync|stage-linux|build|launch|run [--on-my-desktop] RECIPE…|wsl-setup [--wsl2|--remove]|stage-wsl|wsl2-run|wsl2-record" >&2; exit 64 ;;
esac
