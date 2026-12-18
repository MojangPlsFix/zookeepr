# Provisions a throwaway WSL distro for the WSL journeys and int_wsl_deploy (ROADMAP M3.B2; testing/E2E.md §3.3, §5.3;
# DECISIONS 2026-12-17). CI's `e2e-wsl` imports WSL1 on GitHub's windows-2025 runner (hosted runners cannot run WSL2),
# `just win-e2e-wsl2` imports WSL2 on the developer's PC. As Orca's setup-wsl-test-runtime: Ubuntu's WSL image, pinned by
# SHA-256, imported fresh (an empty home, AC-WSL-01) with `wsl --import`.
#
#   setup.ps1 -Name zk-e2e-ubuntu -Version 1 [-Variant default|nointerop] [-Root DIR]   import (replacing a stale one)
#   setup.ps1 -Name zk-e2e-ubuntu -Remove [-Root DIR]                                     unregister and delete it
#
# Only names starting with `zk-e2e-` or `zk-ci-` are touched, so a developer's own distros never are. The distro gets
# user `zk` (uid 1000, the default user), Linux git, `appendWindowsPath=false`, systemd on WSL2 (WSL1 has none) and,
# for `-Variant nointerop`, `[interop] enabled=false` (E2E-21 step 5).
param(
    [Parameter(Mandatory)][string]$Name,
    [ValidateSet(1, 2)][int]$Version = 1,
    [ValidateSet('default', 'nointerop')][string]$Variant = 'default',
    [string]$Root = (Join-Path ([IO.Path]::GetTempPath()) 'zk-wsl'),
    [switch]$Remove
)
$ErrorActionPreference = 'Stop'
$ImageUrl = 'https://releases.ubuntu.com/24.04.4/ubuntu-24.04.4-wsl-amd64.wsl'
$ImageSha256 = '9b2f7730dc68227dd04a9f3e5eab86ad85caf556b8606ad94f1f29ff5c4fd3f5'

if ($Name -notmatch '^zk-(e2e|ci)-[A-Za-z0-9.-]+$') { throw "refusing distro '$Name': only zk-e2e-* and zk-ci-* are test distros" }
$wsl = Join-Path $env:SystemRoot 'System32\wsl.exe'

# wsl.exe prints UTF-8 instead of UTF-16 with WSL_UTF8=1.
$env:WSL_UTF8 = '1'

# The names of the registered distros.
function Get-Distros {
    @(& $wsl --list --quiet 2>$null | ForEach-Object { "$_".Trim([char]0, ' ', "`r") } | Where-Object { $_ })
}

function Invoke-Wsl([string[]]$WslArgs, [string]$What) {
    & $wsl @WslArgs
    if ($LASTEXITCODE -ne 0) { throw "${What}: wsl.exe $($WslArgs -join ' ') exited $LASTEXITCODE" }
}

$distroDir = Join-Path $Root "distros\$Name"
if ((Get-Distros) -contains $Name) {
    Invoke-Wsl @('--unregister', $Name) 'unregister the previous distro'
}
if (Test-Path $distroDir) { Remove-Item -Recurse -Force $distroDir }
if ($Remove) {
    "wsl-setup: $Name removed"
    exit 0
}

$images = Join-Path $Root 'images'
New-Item -ItemType Directory -Force $images, $distroDir | Out-Null
$image = Join-Path $images ([IO.Path]::GetFileName($ImageUrl))
if (-not (Test-Path $image) -or (Get-FileHash $image -Algorithm SHA256).Hash.ToLowerInvariant() -ne $ImageSha256) {
    "wsl-setup: downloading $ImageUrl"
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest $ImageUrl -OutFile "$image.part"
    $got = (Get-FileHash "$image.part" -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($got -ne $ImageSha256) { Remove-Item -Force "$image.part"; throw "Ubuntu WSL image checksum mismatch: $got" }
    Move-Item -Force "$image.part" $image
}

Invoke-Wsl @('--import', $Name, $distroDir, $image, '--version', "$Version") "import $Name as WSL$Version"
$systemd = if ($Version -eq 2) { 'true' } else { 'false' }
$interop = if ($Variant -eq 'nointerop') { 'false' } else { 'true' }
# LF only: the script runs under /bin/sh.
$provision = @(
    'set -eu',
    'getent passwd zk >/dev/null || useradd --create-home --uid 1000 --user-group --shell /bin/bash zk',
    'command -v git >/dev/null || { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq git; }',
    # The image''s first-run setup (user creation prompt) is not wanted: the user exists and wsl.conf names it.
    'rm -f /etc/wsl-distribution.conf',
    "printf '[user]\ndefault=zk\n[boot]\nsystemd=$systemd\n[interop]\nenabled=$interop\nappendWindowsPath=false\n' > /etc/wsl.conf"
) -join "`n"
Invoke-Wsl @('--distribution', $Name, '--user', 'root', '--exec', '/bin/sh', '-c', $provision) "provision $Name"
Invoke-Wsl @('--terminate', $Name) "restart $Name"

$who = (& $wsl --distribution $Name --exec /usr/bin/id -un | Out-String).Trim()
if ($LASTEXITCODE -ne 0 -or $who -ne 'zk') { throw "$Name does not start as zk (got '$who')" }
if ($systemd -eq 'true') {
    # `degraded` is the usual state of a WSL distro (a unit that needs hardware); the user manager works.
    # No double quotes: Windows PowerShell 5.1 drops them from a native command's arguments.
    $wait = 'state=$(timeout 60 systemctl is-system-running --wait); echo systemd: $state; case $state in running|degraded) exit 0;; esac; exit 1'
    Invoke-Wsl @('--distribution', $Name, '--user', 'root', '--exec', '/bin/sh', '-c', $wait) "systemd in $Name"
}
& $wsl --distribution $Name --exec /usr/bin/git --version
& $wsl --list --verbose
"wsl-setup: $Name ready (WSL$Version, $Variant, $distroDir)"
