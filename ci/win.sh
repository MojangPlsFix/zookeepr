#!/usr/bin/env bash
# WSL -> native Windows dev loop (D17, PLAN §Windows build). Subcommands, driven by `just win`:
#   preflight     check the Windows-side toolchain and print what is missing
#   sync          make the Windows clone C:\dev\zookeepr equal to this WSL revision (a temp commit for dirty trees)
#   stage-linux   copy the musl `zookeepr` to C:\dev\zookeepr\target\stage\linux\zookeepr
#   build         run `just build-win` inside the Windows clone
#   launch        start the staged app with a dev ZOOKEEPR_HOME
#   run RECIPE…   `just fetch`, then `just RECIPE…` inside the Windows clone (`just win-test-int`, `just win-e2e`)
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
cmd() { (cd /mnt/c && "$WIN_CMD" /d /c "set PATH=$win_path;%PATH%&& $*" 2>&1) | tr -d '\r'; }

# ps SCRIPT: run PowerShell source through -EncodedCommand (no quoting trouble across the WSL boundary).
ps() {
    local b64
    b64=$(printf '%s' "$1" | iconv -f UTF-8 -t UTF-16LE | base64 -w0)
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
    git push --quiet --force "$bare_wsl" "$sha:$ref"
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

run() {
    cmd "cd /d $WIN_CLONE && just fetch && just $*"
}

launch() {
    ps '
$ErrorActionPreference = "Stop"
$dir = Join-Path $env:LOCALAPPDATA "zookeepr-dev"
$zkHome = Join-Path $env:LOCALAPPDATA "zookeepr-dev-home"
$exe = Join-Path $dir "zookeepr-app.exe"
if (-not (Test-Path $exe)) { throw "$exe is missing: the build did not stage it" }
New-Item -ItemType Directory -Force $zkHome | Out-Null
$env:ZOOKEEPR_HOME = $zkHome
Start-Process -FilePath $exe -WorkingDirectory $dir
"win: launched $exe with ZOOKEEPR_HOME=$zkHome"
'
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
launch) launch ;;
run) shift; run "$@" ;;
*) echo "usage: $0 preflight|gc|sync|stage-linux|build|launch|run RECIPE…" >&2; exit 64 ;;
esac
