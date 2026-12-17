# The release-time WSL2 run (DECISIONS 2026-12-17, testing/E2E.md §5.3), started by `just win-e2e-wsl2` (ci/win.sh
# wsl2-run) detached from WSL: its `wsl --shutdown` step stops every distro, the dev box that started it included.
# Imports the three test distros as WSL2 (ci/wsl/setup.ps1), runs `just e2e-wsl --wsl2` in the Windows clone with
# ZOOKEEPR_TEST_ALLOW_WSL_SHUTDOWN=1, unregisters the distros, and writes target\e2e-wsl2\<commit>.json, which
# `just win-e2e-wsl2 --record` turns into the note refs/notes/e2e-wsl2 of the commit.
#   run-wsl2.ps1 -Clone C:\dev\zookeepr -Commit <sha>
param(
    [Parameter(Mandatory)][string]$Clone,
    [Parameter(Mandatory)][string]$Commit
)
$ErrorActionPreference = 'Stop'
$out = Join-Path $Clone 'target\e2e-wsl2'
New-Item -ItemType Directory -Force $out | Out-Null
$log = Join-Path $out "$Commit.log"
$result = Join-Path $out "$Commit.json"
$env:WSL_UTF8 = '1'
# A process started through WMI has the user's environment, not the dev shell's: the tools ci/win.sh puts first.
$env:PATH = @(
    (Join-Path $env:USERPROFILE '.cargo\bin'), (Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Links'),
    (Join-Path $env:ProgramFiles 'Git\bin'), (Join-Path $env:ProgramFiles 'Git\usr\bin'), $env:PATH
) -join ';'
$distros = @(
    @(($env:ZOOKEEPR_TEST_WSL_DISTRO, 'zk-e2e-ubuntu' | Where-Object { $_ } | Select-Object -First 1), 'default'),
    @(($env:ZOOKEEPR_TEST_WSL_SECOND, 'zk-e2e-second' | Where-Object { $_ } | Select-Object -First 1), 'default'),
    @(($env:ZOOKEEPR_TEST_WSL_NOINTEROP, 'zk-e2e-nointerop' | Where-Object { $_ } | Select-Object -First 1), 'nointerop')
)
$env:ZOOKEEPR_TEST_WSL_DISTRO = $distros[0][0]
$env:ZOOKEEPR_TEST_WSL_SECOND = $distros[1][0]
$env:ZOOKEEPR_TEST_WSL_NOINTEROP = $distros[2][0]
$setup = Join-Path $Clone 'ci\wsl\setup.ps1'
$root = "$Clone-wsl"
$code = -1
$started = (Get-Date).ToUniversalTime().ToString('o')
& {
    try {
        Set-Location $Clone
        $head = (git rev-parse HEAD).Trim()
        if ($head -ne $Commit) { throw "the clone is at $head, not $Commit" }
        foreach ($d in $distros) { & $setup -Name $d[0] -Version 2 -Variant $d[1] -Root $root }
        $env:ZOOKEEPR_TEST_ALLOW_WSL_SHUTDOWN = '1'
        just fetch
        if ($LASTEXITCODE -ne 0) { throw "just fetch exited $LASTEXITCODE" }
        just e2e-wsl --wsl2
        $script:code = $LASTEXITCODE
    } catch {
        "run-wsl2: $_"
    } finally {
        foreach ($d in $distros) { try { & $setup -Name $d[0] -Remove -Root $root } catch { "run-wsl2: $_" } }
    }
} *>&1 | Tee-Object -FilePath $log
$wslVersion = (& (Join-Path $env:SystemRoot 'System32\wsl.exe') --version | Out-String).Trim()
$json = [ordered]@{
    commit = $Commit
    result = if ($code -eq 0) { 'pass' } else { 'fail' }
    exit_code = $code
    started = $started
    finished = (Get-Date).ToUniversalTime().ToString('o')
    host = $env:COMPUTERNAME
    wsl_version = $wslVersion
    summary = @(Get-Content $log | Select-String -Pattern '^\s*Summary \[' | ForEach-Object { $_.Line.Trim() })
} | ConvertTo-Json
# UTF-8 without a BOM (Windows PowerShell's Set-Content would write one): ci/win.sh reads it as JSON.
[IO.File]::WriteAllText($result, $json)
