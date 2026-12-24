# Windows side of `just fetch`: the official ghostty-vt Windows zip and the Microsoft ConPTY nupkg, SHA-256
# pinned (pins come from the justfile through the environment, same as ci/fetch.sh). The libghostty-vt source
# and deps tarballs are Zig-build inputs and only fetched on Linux. Written for Windows PowerShell 5.1 and 7.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Pin($name) {
    $v = [Environment]::GetEnvironmentVariable($name)
    if (-not $v) { throw "$name is not set: run through just (the pins live in the justfile)" }
    return $v
}
$ver = Pin 'GHOSTTY_VT_VERSION'
$base = Pin 'GHOSTTY_VT_URL_BASE'
$winSha = Pin 'GHOSTTY_VT_WIN_SHA256'
$cpVer = Pin 'CONPTY_VERSION'
$cpUrl = Pin 'CONPTY_URL'
$cpSha = Pin 'CONPTY_NUPKG_SHA256'
$cpDllSha = Pin 'CONPTY_DLL_SHA256'
$cpConSha = Pin 'CONPTY_OPENCONSOLE_SHA256'

$root = Split-Path -Parent $PSScriptRoot
$tp = Join-Path $root 'third_party'
$stamps = Join-Path $tp '.stamps'
New-Item -ItemType Directory -Force $stamps | Out-Null

# .NET, not Get-FileHash: that cmdlet fails when PowerShell 7 starts under 5.1.
function Sha256($path) {
    $stream = [IO.File]::OpenRead($path)
    try {
        $hash = [Security.Cryptography.SHA256]::Create().ComputeHash($stream)
        return -join ($hash | ForEach-Object { $_.ToString('x2') })
    } finally { $stream.Close() }
}

function Verify($path, $want) {
    $got = Sha256 $path
    if ($got -ne $want) { throw "${path}: sha256 $got, expected $want" }
}

function Download($name, $url, $sha) {
    $dest = Join-Path $tp $name
    if (Test-Path $dest) {
        $got = Sha256 $dest
        if ($got -ne $sha) {
            throw "${dest}: sha256 $got, expected $sha (corrupt or replaced file: delete it and run ``just fetch`` again)"
        }
        Write-Host "ok   $name"
        return
    }
    Write-Host "get  $name"
    $part = "$dest.part"
    if (Test-Path $part) { Remove-Item -Force $part }
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $part
    try { Verify $part $sha } catch { Remove-Item -Force $part; throw }
    Move-Item -Force $part $dest
}

# Run $action unless the stamp for this exact archive hash is current and $check exists.
function Unpack($name, $sha, $check, [scriptblock]$action) {
    $stamp = Join-Path $stamps $name
    if ((Test-Path (Join-Path $tp $check)) -and (Test-Path $stamp) -and ((Get-Content -Raw $stamp) -eq $sha)) { return }
    & $action
    if (-not (Test-Path (Join-Path $tp $check))) { throw "${name}: expected $check after unpacking" }
    [IO.File]::WriteAllText($stamp, $sha)
}

$win = "ghostty-vt-$ver-x86_64-windows-gnu.zip"
$nupkg = "Microsoft.Windows.Console.ConPTY.$cpVer.nupkg"
Add-Type -AssemblyName System.IO.Compression.FileSystem
Download $win "$base/$win" $winSha
Download $nupkg $cpUrl $cpSha

# bin\ghostty-vt.dll (+ .pdb), lib\ghostty-vt.lib (import lib), include\.
Unpack $win $winSha "ghostty-vt-$ver-x86_64-windows-gnu\bin\ghostty-vt.dll" {
    $dir = Join-Path $tp "ghostty-vt-$ver-x86_64-windows-gnu"
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    # .NET's ZipFile, not Expand-Archive: powershell.exe launched from pwsh inherits a PSModulePath whose
    # Microsoft.PowerShell.Archive fails with MethodCountCouldNotFindBest (seen on windows-2022 runners; windows-2025 not re-checked).
    [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $tp $win), $tp)
}

# third_party\conpty\conpty.dll and third_party\conpty\x64\OpenConsole.exe, the layout shipped beside zookeepr.exe.
# Every version unpacks into the same folder, so only the files themselves say which one is there: after a switch of
# branches they may be another pin's.
$dest = Join-Path $tp 'conpty'
$pinned = @{ 'conpty.dll' = $cpDllSha; 'x64\OpenConsole.exe' = $cpConSha }
$stale = $pinned.Keys | Where-Object {
    $f = Join-Path $dest $_
    -not (Test-Path $f) -or (Sha256 $f) -ne $pinned[$_]
}
if ($stale) {
    $work = Join-Path ([IO.Path]::GetTempPath()) "zk-conpty-$cpVer"
    if (Test-Path $work) { Remove-Item -Recurse -Force $work }
    [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $tp $nupkg), $work)
    $dll = Join-Path $work 'runtimes\win-x64\native\conpty.dll'
    $con = Join-Path $work 'build\native\runtimes\x64\OpenConsole.exe'
    Verify $dll $cpDllSha
    Verify $con $cpConSha
    if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
    New-Item -ItemType Directory -Force (Join-Path $dest 'x64') | Out-Null
    Copy-Item -Force $dll (Join-Path $dest 'conpty.dll')
    Copy-Item -Force $con (Join-Path $dest 'x64\OpenConsole.exe')
    # The nupkg's own dates are older than an existing build, whose `rerun-if-changed` (crates/zookeepr/build.rs) would
    # then keep the previous version's files beside the binaries.
    foreach ($f in 'conpty.dll', 'x64\OpenConsole.exe') { (Get-Item (Join-Path $dest $f)).LastWriteTime = Get-Date }
    Remove-Item -Recurse -Force $work
}

Write-Host "fetch: third_party\ is up to date (ghostty-vt $ver Windows zip, ConPTY $cpVer)"
