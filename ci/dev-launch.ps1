# Starts a dev zookeepr-app on Windows with its own ZOOKEEPR_HOME (`ci/win.sh launch`; `just dogfood-check` on Windows):
#   ci/dev-launch.ps1 [-Dir DIR] [-ZkHome DIR] [-Isolated] [-Network]
# DIR holds zookeepr-app.exe and its zookeepr.exe (default %LOCALAPPDATA%\zookeepr-dev, where `just build-win` stages
# them); the home defaults to %LOCALAPPDATA%\zookeepr-dev-home. Without -Isolated the app may use the real home: its
# cores find the real harnesses, and what the user sets up on its Agents page goes into the real harness config dirs
# (User decisions 2026-12-22). -Network lets it read the usage of the real accounts, which an isolated instance never
# does otherwise. Prints the app's process id last.
# Started from a zookeepr terminal (the daily driver), the app gets none of that terminal's variables and not its bin
# dir on PATH, so it never reaches the core hosting that terminal (DECISIONS, Agent decisions 2026-12-20: dogfooding).
# WMI starts the app, not this script: a program started from WSL is in the kill-on-close job of the WSL VM, which its
# core could not leave, so its terminals would end with WSL.
param(
    [string]$Dir = (Join-Path $env:LOCALAPPDATA 'zookeepr-dev'),
    [string]$ZkHome = (Join-Path $env:LOCALAPPDATA 'zookeepr-dev-home'),
    [switch]$Isolated,
    [switch]$Network
)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $Dir 'zookeepr-app.exe'
if (-not (Test-Path $exe)) { throw "$exe is missing: the build did not stage it" }
if ($env:ZOOKEEPR_BIN_DIR) {
    $env:Path = (($env:Path -split ';') | Where-Object { $_ -and $_ -ne $env:ZOOKEEPR_BIN_DIR }) -join ';'
}
foreach ($name in 'ZOOKEEPR_SOCKET', 'ZOOKEEPR_TERMINAL_ID', 'ZOOKEEPR_ENV', 'ZOOKEEPR_BIN_DIR') {
    Remove-Item "Env:$name" -ErrorAction SilentlyContinue
}
New-Item -ItemType Directory -Force $ZkHome | Out-Null
$env:ZOOKEEPR_HOME = $ZkHome
if ($Isolated) { Remove-Item Env:ZOOKEEPR_ALLOW_REAL_HOME -ErrorAction SilentlyContinue } else { $env:ZOOKEEPR_ALLOW_REAL_HOME = '1' }
if ($Network) { $env:ZOOKEEPR_ALLOW_NETWORK = '1' } else { Remove-Item Env:ZOOKEEPR_ALLOW_NETWORK -ErrorAction SilentlyContinue }
$startup = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{
    EnvironmentVariables = [string[]](Get-ChildItem Env: | ForEach-Object { "$($_.Name)=$($_.Value)" })
}
$app = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{
    CommandLine = "`"$exe`""; CurrentDirectory = $Dir; ProcessStartupInformation = $startup
}
if ($app.ReturnValue -ne 0) { throw "$exe did not start: Win32_Process.Create returned $($app.ReturnValue)" }
"win: launched $exe with ZOOKEEPR_HOME=$ZkHome$(if (-not $Isolated) { ' and ZOOKEEPR_ALLOW_REAL_HOME=1' })"
$app.ProcessId
