# `just fetch-selftest` on Windows (ROADMAP M0.B4; AC-BUILD-04, AC-PTY-03): the same proof as ci/fetch-selftest.sh for
# ci/fetch.ps1. The artifacts `just fetch` left in third_party\ match the justfile pins, and a copy of ci/fetch.ps1, run
# in sandboxes under a temp dir against a local file:// mirror,
#   - works from a filled cache with no download at all (and again once every stamp is current);
#   - replaces the ConPTY files another branch's pin left in the shared folder;
#   - downloads both artifacts from a correct mirror;
#   - refuses an artifact with one byte flipped in the mirror or in the cache, and an altered pin (one hex digit),
#     leaving nothing at the artifact's final path (no ConPTY files for the nupkg and the two ConPTY file pins).
# The copy runs in this process, where the Invoke-WebRequest function below shadows the cmdlet: it logs every call and
# refuses non-file:// URLs, so the selftest never touches the network. Written for Windows PowerShell 5.1 and 7.
$ErrorActionPreference = 'Stop'

function Pin($name) {
    $v = [Environment]::GetEnvironmentVariable($name)
    if (-not $v) { throw "$name is not set: run through just (the pins live in the justfile)" }
    return $v
}
$ver = Pin 'GHOSTTY_VT_VERSION'
$cpVer = Pin 'CONPTY_VERSION'
foreach ($p in 'GHOSTTY_VT_WIN_SHA256', 'CONPTY_NUPKG_SHA256', 'CONPTY_DLL_SHA256', 'CONPTY_OPENCONSOLE_SHA256') { [void](Pin $p) }

# Artifact file name and the justfile variable pinning it, in ci/fetch.ps1's download order.
$artifacts = @(
    @{ Name = "ghostty-vt-$ver-x86_64-windows-gnu.zip"; Pin = 'GHOSTTY_VT_WIN_SHA256'; Extra = @() },
    @{ Name = "Microsoft.Windows.Console.ConPTY.$cpVer.nupkg"; Pin = 'CONPTY_NUPKG_SHA256'; Extra = @('conpty') }
)
$nupkg = $artifacts[1].Name

function Fail($msg) { throw "fetch-selftest: FAIL $msg" }
function Ok($msg) { Write-Host "ok   $msg" }
function Sha256($path) {
    $stream = [IO.File]::OpenRead($path)
    try {
        $hash = [Security.Cryptography.SHA256]::Create().ComputeHash($stream)
        return -join ($hash | ForEach-Object { $_.ToString('x2') })
    } finally { $stream.Close() }
}
# One hex digit changed.
function Alter($sha) { if ($sha[0] -eq '0') { '1' + $sha.Substring(1) } else { '0' + $sha.Substring(1) } }
# Flip the low bit of the byte in the middle of the file, in place.
function Flip($path) {
    $bytes = [IO.File]::ReadAllBytes($path)
    $i = [int][Math]::Floor($bytes.Length / 2)
    $bytes[$i] = $bytes[$i] -bxor 1
    [IO.File]::WriteAllBytes($path, $bytes)
}

$repo = Split-Path -Parent $PSScriptRoot

# 1. The cached artifacts are the pinned ones.
foreach ($a in $artifacts) {
    $f = Join-Path $repo "third_party\$($a.Name)"
    if (-not (Test-Path $f)) { Fail "$f is missing: run ``just fetch`` first" }
    $want = Pin $a.Pin
    $got = Sha256 $f
    if ($got -ne $want) { Fail "${f}: sha256 $got, expected $($a.Pin)=$want" }
}
Ok 'cached artifacts match the justfile pins'

$global:ZkSelftestDownloads = New-Object System.Collections.ArrayList
# Shadows the cmdlet for the in-process ci/fetch.ps1 copies.
function Invoke-WebRequest {
    param([switch]$UseBasicParsing, [string]$Uri, [string]$OutFile)
    [void]$global:ZkSelftestDownloads.Add($Uri)
    $u = [Uri]$Uri
    if (-not $u.IsFile) { throw "Invoke-WebRequest shim: network URL $Uri refused" }
    Copy-Item -LiteralPath $u.LocalPath -Destination $OutFile
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("zk-fetch-selftest-" + [Guid]::NewGuid().ToString('N'))
$mirror = Join-Path $work 'mirror'
$offline = Join-Path $work 'offline'
New-Item -ItemType Directory -Force $mirror | Out-Null
foreach ($a in $artifacts) { Copy-Item (Join-Path $repo "third_party\$($a.Name)") (Join-Path $mirror $a.Name) }
$script:caseN = 0

# A fresh root with a copy of ci/fetch.ps1; -Cache fills third_party\ with the cached artifacts.
function Sandbox([switch]$Cache) {
    $script:caseN++
    $root = Join-Path $work "case$script:caseN"
    New-Item -ItemType Directory -Force (Join-Path $root 'ci'), (Join-Path $root 'third_party') | Out-Null
    Copy-Item (Join-Path $repo 'ci\fetch.ps1') (Join-Path $root 'ci\fetch.ps1')
    if ($Cache) { foreach ($a in $artifacts) { Copy-Item (Join-Path $mirror $a.Name) (Join-Path $root "third_party\$($a.Name)") } }
    return $root
}

# Run the copy in $root with downloads from $from and the given pin overrides; returns $null or the error message.
function RunFetch($root, $from, [hashtable]$override = @{}) {
    $base = ([Uri]$from).AbsoluteUri
    $set = @{ GHOSTTY_VT_URL_BASE = $base; CONPTY_URL = "$base/$nupkg" } + $override
    $saved = @{}
    foreach ($k in $set.Keys) {
        $saved[$k] = [Environment]::GetEnvironmentVariable($k)
        [Environment]::SetEnvironmentVariable($k, $set[$k])
    }
    $global:ZkSelftestDownloads.Clear()
    try {
        & (Join-Path $root 'ci\fetch.ps1') 6>$null | Out-Null
        return $null
    } catch {
        return $_.Exception.Message
    } finally {
        foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) }
    }
}

function ExpectFail($case, $msg, $pattern) {
    if ($null -eq $msg) { Fail "${case}: ci/fetch.ps1 succeeded" }
    if (-not $msg.Contains($pattern)) { Fail "${case}: no ``$pattern`` in: $msg" }
}
function ExpectAbsent($case, $root, $paths) {
    foreach ($p in $paths) { if (Test-Path (Join-Path $root "third_party\$p")) { Fail "${case}: third_party\$p exists" } }
}

try {
    # 2. Cached: no download at all, everything unpacked; a second run with current stamps is a no-op.
    $root = Sandbox -Cache
    $started = (Get-Date).AddSeconds(-2)
    $msg = RunFetch $root $offline
    if ($null -ne $msg) { Fail "cached: $msg" }
    if ($global:ZkSelftestDownloads.Count -ne 0) { Fail "cached: downloaded $($global:ZkSelftestDownloads -join ', ')" }
    foreach ($p in "ghostty-vt-$ver-x86_64-windows-gnu\bin\ghostty-vt.dll", 'conpty\conpty.dll', 'conpty\x64\OpenConsole.exe') {
        if (-not (Test-Path (Join-Path $root "third_party\$p"))) { Fail "cached: third_party\$p was not unpacked" }
    }
    if ((Sha256 (Join-Path $root 'third_party\conpty\conpty.dll')) -ne (Pin 'CONPTY_DLL_SHA256')) { Fail 'cached: conpty.dll hash' }
    foreach ($p in 'conpty\conpty.dll', 'conpty\x64\OpenConsole.exe') {
        if ((Get-Item (Join-Path $root "third_party\$p")).LastWriteTime -lt $started) { Fail "cached: third_party\$p keeps the nupkg's date, so a build does not see it change" }
    }
    $msg = RunFetch $root $offline
    if ($null -ne $msg -or $global:ZkSelftestDownloads.Count -ne 0) { Fail "cached rerun: $msg $($global:ZkSelftestDownloads -join ', ')" }
    Ok 'cached third_party\ needs no network (first run and rerun)'

    # Another branch's `just fetch` left the files of its pin in the shared folder; this pin's stamps are from before that.
    foreach ($p in 'conpty\conpty.dll', 'conpty\x64\OpenConsole.exe') {
        $f = Join-Path $root "third_party\$p"
        Flip $f
        (Get-Item $f).LastWriteTime = (Get-Date).AddDays(-1)
        $msg = RunFetch $root $offline
        if ($null -ne $msg -or $global:ZkSelftestDownloads.Count -ne 0) { Fail "other pin's ${p}: $msg $($global:ZkSelftestDownloads -join ', ')" }
        if ((Sha256 (Join-Path $root 'third_party\conpty\conpty.dll')) -ne (Pin 'CONPTY_DLL_SHA256') -or
            (Sha256 (Join-Path $root 'third_party\conpty\x64\OpenConsole.exe')) -ne (Pin 'CONPTY_OPENCONSOLE_SHA256')) { Fail "other pin's $p was kept" }
        if ((Get-Item $f).LastWriteTime -lt $started) { Fail "other pin's ${p}: the new file has an old date, so a build does not see it change" }
    }
    Ok 'the ConPTY files of another pin are replaced'

    # 3. A correct mirror: every artifact is downloaded and verified (so the refusals below are the hash checks).
    $root = Sandbox
    $msg = RunFetch $root $mirror
    if ($null -ne $msg) { Fail "mirror: $msg" }
    if ($global:ZkSelftestDownloads.Count -ne $artifacts.Count) { Fail "mirror: expected $($artifacts.Count) downloads, got $($global:ZkSelftestDownloads.Count)" }
    foreach ($a in $artifacts) {
        if ((Sha256 (Join-Path $root "third_party\$($a.Name)")) -ne (Pin $a.Pin)) { Fail "mirror: $($a.Name) hash" }
    }
    Ok "a correct mirror downloads all $($artifacts.Count) artifacts"

    foreach ($a in $artifacts) {
        $n = $a.Name
        $pin = Pin $a.Pin
        $absent = @($n, "$n.part") + $a.Extra

        # 4. One byte flipped in the mirror: refused, nothing at the final path, no partial file left.
        $bad = Join-Path $work "mirror-bad-$n"
        New-Item -ItemType Directory -Force $bad | Out-Null
        foreach ($m in $artifacts) { Copy-Item (Join-Path $mirror $m.Name) (Join-Path $bad $m.Name) }
        Flip (Join-Path $bad $n)
        $root = Sandbox
        ExpectFail "tampered download $n" (RunFetch $root $bad) "expected $pin"
        ExpectAbsent "tampered download $n" $root $absent

        # 5. One byte flipped in the cache: refused without a silent re-download; the bad file stays as it was.
        $root = Sandbox -Cache
        $f = Join-Path $root "third_party\$n"
        Flip $f
        $before = Sha256 $f
        ExpectFail "tampered cache $n" (RunFetch $root $mirror) 'corrupt or replaced file'
        if ($global:ZkSelftestDownloads.Count -ne 0) { Fail "tampered cache ${n}: ci/fetch.ps1 re-downloaded" }
        if ((Sha256 $f) -ne $before) { Fail "tampered cache ${n}: the file was replaced" }
        ExpectAbsent "tampered cache $n" $root $a.Extra

        # 6. The pin altered by one hex digit (AC-PTY-03 for the nupkg): refused, nothing at the final path.
        $root = Sandbox
        ExpectFail "altered pin $($a.Pin)" (RunFetch $root $mirror @{ $a.Pin = (Alter $pin) }) "sha256 $pin"
        ExpectAbsent "altered pin $($a.Pin)" $root $absent
        Ok "${n}: tampered download, tampered cache and altered pin are refused"
    }

    # 7. The two ConPTY files are pinned on their own: an altered pin leaves no ConPTY files.
    foreach ($p in 'CONPTY_DLL_SHA256', 'CONPTY_OPENCONSOLE_SHA256') {
        $root = Sandbox -Cache
        ExpectFail "altered pin $p" (RunFetch $root $offline @{ $p = (Alter (Pin $p)) }) "sha256 $(Pin $p)"
        ExpectAbsent "altered pin $p" $root @('conpty')
        Ok "altered $p is refused, no third_party\conpty"
    }
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
Write-Host 'fetch-selftest: ok'
