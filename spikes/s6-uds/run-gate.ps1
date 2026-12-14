# M0.S6 gate driver. Runs on a GitHub windows-2022 runner (elevated runneradmin). Every phase is isolated in try/catch
# so that one failure still leaves the other measurements in $Results.
param(
    [Parameter(Mandatory)][string]$Exe,
    [string]$Results = 'results'
)
$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$OutputEncoding = [Text.Encoding]::UTF8
New-Item -ItemType Directory -Force $Results | Out-Null
$Results = (Resolve-Path $Results).Path
$verdicts = New-Object System.Collections.Generic.List[string]
$anyFail = $false

function Verdict([string]$Item, [string]$Status, [string]$Detail) {
    if ($Status -eq 'FAIL') { $script:anyFail = $true }
    $verdicts.Add("| $Item | $Status | $($Detail -replace '\|','/' -replace "`r?`n",' ') |")
    Write-Host "VERDICT: [$Status] $Item :: $Detail"
}
function Section([string]$t) { Write-Host "`n===== $t =====" }

# Run the spike exe, tee its output to $Results\<name>.log, return @{Code; Out}.
function Spike([string]$Name, [string[]]$A) {
    Write-Host ">> s6-uds $($A -join ' ')"
    $out = & $script:Bin @A 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $out | Tee-Object -FilePath (Join-Path $Results "$Name.log") | Out-Host
    @{ Code = $code; Out = ($out -join "`n") }
}

# Same as Spike but kills the process after $Sec seconds (a connect to a dead socket may block).
function SpikeT([string]$Name, [string[]]$A, [int]$Sec = 30) {
    Write-Host ">> (timeout ${Sec}s) s6-uds $($A -join ' ')"
    $o = Join-Path $Results "$Name.log"; $e = Join-Path $Results "$Name.err"
    $p = Start-Process -FilePath $script:Bin -ArgumentList $A -RedirectStandardOutput $o -RedirectStandardError $e -PassThru -WindowStyle Hidden
    $timedOut = -not $p.WaitForExit($Sec * 1000)
    if ($timedOut) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    $out = @(Get-Content $o, $e -ErrorAction SilentlyContinue) -join "`n"
    if ($timedOut) { $out += "`nRESULT TIMEOUT after ${Sec}s (process killed)" }
    $out | Out-Host
    $out | Out-File $o -Encoding utf8
    @{ Code = $(if ($timedOut) { -1 } else { $p.ExitCode }); Out = $out; TimedOut = $timedOut }
}

function Defender-Status([string]$Tag) {
    $f = Join-Path $Results "defender-$Tag.txt"
    try {
        $s = Get-MpComputerStatus | Select-Object AMServiceEnabled, AntivirusEnabled, RealTimeProtectionEnabled, BehaviorMonitorEnabled, IoavProtectionEnabled, OnAccessProtectionEnabled, IsTamperProtected, AMProductVersion, AMEngineVersion, AntivirusSignatureVersion, AntivirusSignatureLastUpdated
        $p = Get-MpPreference | Select-Object DisableRealtimeMonitoring, DisableBehaviorMonitoring, DisableIOAVProtection, DisableScriptScanning, ExclusionPath, ExclusionProcess
        ($s | Format-List | Out-String) + ($p | Format-List | Out-String) | Tee-Object -FilePath $f | Out-Host
        return $s
    } catch {
        "Get-MpComputerStatus failed: $_" | Tee-Object -FilePath $f | Out-Host
        return $null
    }
}

# ---------------------------------------------------------------- setup
Section 'setup'
$work = 'C:\zk-s6-test'
New-Item -ItemType Directory -Force "$work\bin", "$work\out" | Out-Null
Copy-Item $Exe "$work\bin\s6-uds.exe" -Force
$Bin = "$work\bin\s6-uds.exe"
$usersSid = '*S-1-5-32-545'
icacls $work /grant "${usersSid}:(OI)(CI)RX" | Out-Null
icacls "$work\out" /grant "${usersSid}:(OI)(CI)M" | Out-Null
Get-CimInstance Win32_OperatingSystem | Select-Object Caption, Version, BuildNumber | Format-List | Out-String | Tee-Object -FilePath "$Results\os.txt" | Out-Host
$info = Spike 'info' @('info')
$userName = "$env:USERDOMAIN\$env:USERNAME"
$localAppData = $env:LOCALAPPDATA

# ---------------------------------------------------------------- Defender
Section 'Defender (as found)'
$def0 = Defender-Status 'as-found'
$defAsFound = if ($def0) { "AM=$($def0.AMServiceEnabled) RTP=$($def0.RealTimeProtectionEnabled) IOAV=$($def0.IoavProtectionEnabled) Behavior=$($def0.BehaviorMonitorEnabled) sig=$($def0.AntivirusSignatureVersion) engine=$($def0.AMEngineVersion)" } else { 'unavailable' }

# ---------------------------------------------------------------- G1 echo (Defender state as found)
Section 'G1 echo 1 GiB, Defender as found'
$echoRows = @()
function Echo-Run([string]$Tag, [string[]]$A) {
    $r = Spike "echo-$Tag" (@('echo', '--path', "$work\echo-$Tag.sock") + $A)
    $mm = [regex]::Match($r.Out, 'elapsed=([\d.]+)s payload=([\d.]+) MiB/s \(each direction\), moved=([\d.]+) MiB/s')
    $pass = $r.Out -match 'ECHO VERDICT PASS'
    $row = "{0} | {1} | {2} | {3} | {4}" -f $Tag, ($A -join ' '), $(if ($pass) { 'PASS' } else { 'FAIL' }), $mm.Groups[1].Value, "$($mm.Groups[2].Value) / $($mm.Groups[3].Value)"
    $script:echoRows += $row
    return $pass
}
$g1 = $true
$g1 = (Echo-Run 'asfound-1GiB-64KiB' @('--bytes', '1073741824', '--chunk', '65536')) -and $g1
$g1 = (Echo-Run 'asfound-1GiB-jitter256KiB' @('--bytes', '1073741824', '--chunk', '262144', '--jitter')) -and $g1
$g1 = (Echo-Run 'asfound-256MiB-4KiB' @('--bytes', '268435456', '--chunk', '4096')) -and $g1
$g1 = (Echo-Run 'asfound-256MiB-jitter-1KiB' @('--bytes', '268435456', '--chunk', '1024', '--jitter')) -and $g1
$g1 = (Echo-Run 'asfound-1GiB-1MiB' @('--bytes', '1073741824', '--chunk', '1048576')) -and $g1

# ---------------------------------------------------------------- Defender forced on
Section 'Defender forced on'
try {
    Set-MpPreference -DisableRealtimeMonitoring $false -DisableBehaviorMonitoring $false -DisableIOAVProtection $false -DisableScriptScanning $false -ErrorAction Stop
    Write-Host 'Set-MpPreference ok'
} catch { Write-Host "Set-MpPreference failed: $_" }
try { Start-Service WinDefend -ErrorAction Stop } catch { Write-Host "Start-Service WinDefend: $_" }
# The runner image excludes C:\ and D:\ from scanning; remove the exclusions so Defender really inspects the test files.
$exBefore = @((Get-MpPreference).ExclusionPath)
try { Remove-MpPreference -ExclusionPath $exBefore -ErrorAction Stop; Write-Host "removed exclusions: $($exBefore -join ', ')" } catch { Write-Host "Remove-MpPreference failed: $_" }
Start-Sleep -Seconds 5
$def1 = Defender-Status 'forced-on'
$exAfter = @((Get-MpPreference).ExclusionPath)
# Proof that real-time scanning is live: the EICAR test string (split so this file itself is not flagged) must be removed.
$eicar = 'X5O!P%@AP[4\PZX54(P^)7CC)7}' + '$EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*'
$eicarPath = "$work\eicar-probe.txt"
$eicarBlocked = $false
try {
    [IO.File]::WriteAllText($eicarPath, $eicar)
    for ($i = 0; $i -lt 30; $i++) { Start-Sleep -Milliseconds 500; if (-not (Test-Path $eicarPath)) { $eicarBlocked = $true; break } }
    if (-not $eicarBlocked) { try { $null = Get-Content $eicarPath -ErrorAction Stop } catch { $eicarBlocked = $true } }
} catch { $eicarBlocked = $true; Write-Host "EICAR write refused: $_" }
Remove-Item $eicarPath -Force -ErrorAction SilentlyContinue
"EICAR probe blocked by Defender: $eicarBlocked; exclusions before: $($exBefore -join ', '); after: $($exAfter -join ', ')" | Tee-Object -FilePath "$Results\defender-eicar.txt" | Out-Host
$defOn = $def1 -and $def1.RealTimeProtectionEnabled -and $def1.AntivirusEnabled -and $eicarBlocked
$defForced = if ($def1) { "exclusions=[$($exAfter -join ',')] eicar_blocked=$eicarBlocked AM=$($def1.AMServiceEnabled) RTP=$($def1.RealTimeProtectionEnabled) IOAV=$($def1.IoavProtectionEnabled) Behavior=$($def1.BehaviorMonitorEnabled) sig=$($def1.AntivirusSignatureVersion)" } else { 'unavailable' }
Section 'G1 echo, Defender real-time protection on'
$g1on = $true
$g1on = (Echo-Run 'defon-1GiB-64KiB' @('--bytes', '1073741824', '--chunk', '65536')) -and $g1on
$g1on = (Echo-Run 'defon-1GiB-jitter256KiB' @('--bytes', '1073741824', '--chunk', '262144', '--jitter')) -and $g1on
$echoRows | Out-File "$Results\echo-table.txt" -Encoding utf8
Verdict 'Concurrent reader+writer threads round-trip 1 GiB, no corruption' $(if ($g1 -and $g1on) { 'PASS' } else { 'FAIL' }) "see echo table (all runs byte-exact); runs: as-found=$g1, Defender-on=$g1on"

# ---------------------------------------------------------------- G2 path length
Section 'G2 path length'
$suffixRun = '\zookeepr\run\core.sock'
$maxLocal = 107 - $suffixRun.Length
$maxUser = 107 - 'C:\Users\'.Length - '\AppData\Local'.Length - $suffixRun.Length
Write-Host "suffix $($suffixRun.Length) bytes; max %LOCALAPPDATA% = $maxLocal bytes (107 + NUL = 108); max username in C:\Users\<u>\AppData\Local = $maxUser bytes"
$p1 = Spike 'pathlen-users' @('pathlen', '--prefix', 'C:\Users', '--suffix', '\AppData\Local\zookeepr\run\core.sock', '--lens', '100,105,106,107,108,109,110')
$simRoot = "$localAppData\zk-s6-sim"
$p2 = Spike 'pathlen-localappdata' @('pathlen', '--prefix', $simRoot, '--suffix', $suffixRun, '--lens', '105,106,107,108,109')
$p3 = Spike 'pathlen-user-nonascii' @('pathlen', '--prefix', 'C:\Users', '--suffix', '\AppData\Local\zookeepr\run\core.sock', '--user', "zk-s6-Zo$([char]0xEB)-$([char]0x65E5)$([char]0x672C)$([char]0x8A9E)-$([char]::ConvertFromUtf32(0x1F600))")
$p4 = Spike 'pathlen-user-cjk-max' @('pathlen', '--prefix', 'C:\Users', '--suffix', '\AppData\Local\zookeepr\run\core.sock', '--user', ([string]([char]0x65E5) * 20 + 'a'))   # 20 x 3 B + 1 = 61 B: the longest username
$p5 = Spike 'pathlen-user-cjk-over' @('pathlen', '--prefix', 'C:\Users', '--suffix', '\AppData\Local\zookeepr\run\core.sock', '--user', ([string]([char]0x65E5) * 21))        # 63 B: must fail
$g2 = ($p1.Code -eq 0) -and ($p2.Code -eq 0) -and ($p3.Code -eq 0) -and ($p4.Code -eq 0) -and ($p5.Code -eq 0)
Verdict 'Socket path < 108 UTF-8 bytes incl. NUL, non-ASCII components' $(if ($g2) { 'PASS' } else { 'FAIL' }) "max %LOCALAPPDATA% $maxLocal B ($($maxLocal - 1) B with the PLAN 106 B margin); max C:\Users\<name> $maxUser B ($([math]::Floor($maxUser/3)) CJK chars); 107 B binds, 108 B rejected; non-ASCII (2/3/4-byte) components bind, connect and list by exact name"

# ---------------------------------------------------------------- G3 ACL
Section 'G3 ACL on %LOCALAPPDATA%\zookeepr\run and the socket'
$runDir = "$localAppData\zookeepr\run"
$sock = "$runDir\core.sock"
Remove-Item "$localAppData\zookeepr" -Recurse -Force -ErrorAction SilentlyContinue
$prep = Spike 'acl-prep-real' @('prep-dir', '--dir', $runDir, '--mode', 'owner')
# Private / control / file-hardened test dirs for the second-user phase (same server processes also serve the real path).
$prepP = Spike 'acl-prep-private' @('prep-dir', '--dir', "$work\private\run", '--mode', 'owner')
$prepO = Spike 'acl-prep-open' @('prep-dir', '--dir', "$work\open\run", '--mode', 'open')
$prepF = Spike 'acl-prep-filehard' @('prep-dir', '--dir', "$work\filehard\run", '--mode', 'open')
$srv1Out = "$Results\serve-1.log"; $srv1Err = "$Results\serve-1.err"
$srv2Out = "$Results\serve-2.log"; $srv2Err = "$Results\serve-2.err"
$srv1 = Start-Process -FilePath $Bin -ArgumentList @('serve', '--path', $sock, '--path', "$work\private\run\core.sock", '--path', "$work\open\run\core.sock", '--seconds', '420') -RedirectStandardOutput $srv1Out -RedirectStandardError $srv1Err -PassThru -WindowStyle Hidden
$srv2 = Start-Process -FilePath $Bin -ArgumentList @('serve', '--path', "$work\filehard\run\core.sock", '--harden-file', '--seconds', '420') -RedirectStandardOutput $srv2Out -RedirectStandardError $srv2Err -PassThru -WindowStyle Hidden
for ($i = 0; $i -lt 60; $i++) {
    if ((Test-Path $srv1Out) -and (Test-Path $srv2Out) -and ((Get-Content $srv1Out -Raw) -match 'SERVE READY') -and ((Get-Content $srv2Out -Raw) -match 'SERVE READY')) { break }
    Start-Sleep -Milliseconds 500
}
Get-Content $srv1Out, $srv2Out, $srv1Err, $srv2Err -ErrorAction SilentlyContinue | Out-Host

$aclDir = Spike 'acl-check-dir' @('acl-check', '--path', $runDir, '--dir')
$aclSock = Spike 'acl-check-sock' @('acl-check', '--path', $sock)
$aclFileHard = Spike 'acl-check-sock-filehard' @('acl-check', '--path', "$work\filehard\run\core.sock")

function Icacls-Check([string]$Path, [bool]$ExpectInherited) {
    $lines = & icacls $Path 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $lines | Out-Host
    if ($code -ne 0) {
        $lines = & icacls $Path /L 2>&1 | ForEach-Object { "$_" }
        $code = $LASTEXITCODE
        Write-Host '(retried with /L)'; $lines | Out-Host
    }
    $aces = @($lines | Where-Object { $_ -match ':\((?:[A-Z]+|[A-Z]+,[A-Z,]+)\)' -or $_ -match ':\(\w+\)' })
    $short = $env:USERNAME
    $only = ($aces.Count -ge 1) -and (@($aces | Where-Object { $_ -notmatch "\\$([regex]::Escape($short)):" }).Count -eq 0)
    $inh = @($aces | Where-Object { $_ -match ':\(I\)' }).Count -gt 0
    @{ Code = $code; Lines = $lines; AceCount = $aces.Count; OnlyUser = $only; Inherited = $inh }
}
$icDir = Icacls-Check $runDir $false
$icSock = Icacls-Check $sock $true
($icDir.Lines + '---' + $icSock.Lines) | Out-File "$Results\icacls-real.txt" -Encoding utf8
$dirOk = ($icDir.Code -eq 0) -and $icDir.OnlyUser -and (-not $icDir.Inherited) -and ($icDir.AceCount -eq 1)
$sockOk = ($icSock.Code -eq 0) -and $icSock.OnlyUser -and ($icSock.AceCount -eq 1)
Verdict 'icacls: run dir is user-only (explicit protected DACL)' $(if ($dirOk -and $aclDir.Code -eq 0) { 'PASS' } else { 'FAIL' }) "icacls ace_count=$($icDir.AceCount) only_user=$($icDir.OnlyUser) inherited=$($icDir.Inherited); API check exit=$($aclDir.Code)"
Verdict 'icacls: socket file is user-only (inherited from run dir)' $(if ($sockOk -and $aclSock.Code -eq 0) { 'PASS' } else { 'FAIL' }) "icacls ace_count=$($icSock.AceCount) only_user=$($icSock.OnlyUser) inherited=$($icSock.Inherited); API check exit=$($aclSock.Code)"
Verdict 'Explicit file DACL on the socket (SetNamedSecurityInfo) works' $(if ($aclFileHard.Code -eq 0) { 'PASS' } else { 'FAIL' }) ($aclFileHard.Out -replace "`n", ' ')

# Owner-side positive controls: the owner can connect to every socket.
$own = @()
foreach ($p in @($sock, "$work\private\run\core.sock", "$work\open\run\core.sock", "$work\filehard\run\core.sock")) {
    $r = Spike ("connect-owner-" + ($p -replace '[:\\]', '_')) @('connect', '--path', $p)
    $own += "$p => exit $($r.Code)"
}
$ownerOk = -not ($own | Where-Object { $_ -notmatch 'exit 0$' })
Verdict 'Owner can connect to the user-only socket and dirs' $(if ($ownerOk) { 'PASS' } else { 'FAIL' }) ($own -join '; ')

# ---------------------------------------------------------------- G4 second user
Section 'G4 second local user'
$u2 = 'zkspike2'
$pw = 'Zk!' + [guid]::NewGuid().ToString('N') + 'aA1'
Write-Host "::add-mask::$pw"
$secondUser = $false
try {
    & net user $u2 /delete 2>$null | Out-Null
    $o = & net user $u2 $pw /add /y 2>&1
    $o | Out-Host
    $secondUser = ($LASTEXITCODE -eq 0)
    & net user $u2 | Out-File "$Results\net-user-zkspike2.txt" -Encoding utf8
} catch { Write-Host "net user failed: $_" }

$sec = ConvertTo-SecureString $pw -AsPlainText -Force
$cred = New-Object System.Management.Automation.PSCredential("$env:COMPUTERNAME\$u2", $sec)
$methodLog = @()
function Invoke-AsUser([string]$Path, [string]$Tag) {
    $outf = "$work\out\$Tag.txt"
    Remove-Item $outf -ErrorAction SilentlyContinue
    $argl = "connect --path $Path --out $outf"
    foreach ($m in 'pwsh-start-process', 'powershell51-start-process', 'schtasks') {
        try {
            switch ($m) {
                'pwsh-start-process' {
                    $p = Start-Process -FilePath $Bin -ArgumentList $argl -Credential $cred -WorkingDirectory "$work\out" -LoadUserProfile -Wait -PassThru -WindowStyle Hidden -ErrorAction Stop
                    Write-Host "[$m] exit $($p.ExitCode)"
                }
                'powershell51-start-process' {
                    $env:ZK_PW = $pw; $env:ZK_USER = "$env:COMPUTERNAME\$u2"; $env:ZK_EXE = $Bin; $env:ZK_ARGS = $argl
                    & powershell.exe -NoProfile -NonInteractive -Command '$s = ConvertTo-SecureString $env:ZK_PW -AsPlainText -Force; $c = New-Object PSCredential($env:ZK_USER, $s); $p = Start-Process -FilePath $env:ZK_EXE -ArgumentList $env:ZK_ARGS -Credential $c -WorkingDirectory C:\zk-s6-test\out -Wait -PassThru -WindowStyle Hidden; exit $p.ExitCode' 2>&1 | Out-Host
                    Write-Host "[$m] exit $LASTEXITCODE"
                    Remove-Item Env:ZK_PW, Env:ZK_USER, Env:ZK_EXE, Env:ZK_ARGS -ErrorAction SilentlyContinue
                }
                'schtasks' {
                    $tn = "zk-s6-$Tag"
                    & schtasks /Create /TN $tn /TR "$Bin $argl" /SC ONCE /ST 23:59 /RU "$env:COMPUTERNAME\$u2" /RP $pw /RL LIMITED /F 2>&1 | Out-Host
                    & schtasks /Run /TN $tn 2>&1 | Out-Host
                    for ($i = 0; $i -lt 60 -and -not (Test-Path $outf); $i++) { Start-Sleep -Milliseconds 500 }
                    & schtasks /Query /TN $tn /V /FO LIST 2>&1 | Select-String 'Last Result|Status|Run As User' | Out-Host
                    & schtasks /Delete /TN $tn /F 2>&1 | Out-Null
                }
            }
        } catch { Write-Host "[$m] failed: $_" }
        if (Test-Path $outf) { $script:methodLog += "$Tag via $m"; return @{ Method = $m; Out = ((Get-Content $outf) -join "`n") } }
        Write-Host "[$m] produced no output file"
    }
    return $null
}

$g4 = 'NOT-RUN'; $g4Detail = ''
if (-not $secondUser) {
    $g4Detail = 'net user /add failed'
} else {
    $targets = [ordered]@{
        'private'  = "$work\private\run\core.sock"   # dir owner-only
        'open'     = "$work\open\run\core.sock"      # control: dir+file open to Users
        'filehard' = "$work\filehard\run\core.sock"  # dir open, socket file owner-only DACL
        'real'     = $sock                           # %LOCALAPPDATA%\zookeepr\run\core.sock
    }
    $res = @{}
    foreach ($k in $targets.Keys) { $res[$k] = Invoke-AsUser $targets[$k] "u2-$k" }
    $res.GetEnumerator() | ForEach-Object { "[$($_.Key)] $($_.Value.Method): $($_.Value.Out)" } | Out-File "$Results\second-user.txt" -Encoding utf8
    Get-Content "$Results\second-user.txt" -ErrorAction SilentlyContinue | Out-Host
    $rows = @()
    foreach ($k in $targets.Keys) { $rows += "$k=" + $(if (-not $res[$k]) { 'no-run' } elseif ($res[$k].Out -match 'RESULT ok') { 'connected' } elseif ($res[$k].Out -match 'RESULT denied-or-failed') { ($res[$k].Out -split "`n" | Select-String 'RESULT denied' | Select-Object -First 1).ToString().Trim() } else { 'unknown' }) }
    $g4Detail = $rows -join '; '
    $u2sid = (Get-LocalUser -Name $u2).SID.Value
    Write-Host "second user SID: $u2sid; this process: $((Get-LocalUser | Where-Object { $_.SID.Value -like '*-500' }).Name)"
    $ranAsU2 = $res['open'] -and ($res['open'].Out -match [regex]::Escape("token-sid=$u2sid"))
    if (-not $res['open']) { $g4 = 'NOT-RUN'; $g4Detail = "could not start a process as $u2 by any method (Start-Process -Credential, powershell.exe 5.1, schtasks); $g4Detail" }
    elseif (-not $ranAsU2) { $g4 = 'NOT-RUN'; $g4Detail = "ran, but not as ${u2}: $g4Detail" }
    elseif ($res['open'].Out -notmatch 'RESULT ok') { $g4 = 'NOT-RUN'; $g4Detail = "control (open dir) did not connect, so a denial proves nothing: $g4Detail" }
    elseif ($res['private'].Out -match 'RESULT ok') { $g4 = 'FAIL'; $g4Detail = "second user CONNECTED to the user-only socket: $g4Detail" }
    elseif ($res['private'].Out -match 'RESULT denied-or-failed') { $g4 = 'PASS'; $g4Detail = "methods: $($methodLog -join ', '); $g4Detail" }
}
Verdict 'Second local user is denied (control: same user connects to the open dir)' $g4 $g4Detail
if ($secondUser -and $res -and $res['filehard']) {
    Verdict 'Second user denied by the socket file DACL alone (dir open)' $(if ($res['filehard'].Out -match 'RESULT ok') { 'FAIL' } elseif ($res['filehard'].Out -match 'RESULT denied') { 'PASS' } else { 'NOT-RUN' }) ($rows -join '; ')
}
$serveSaw = (Get-Content $srv1Out, $srv2Out -ErrorAction SilentlyContinue | Select-String 'SERVE accepted') | ForEach-Object { $_.Line }
$serveSaw | Out-File "$Results\serve-accepted.txt" -Encoding utf8

# ---------------------------------------------------------------- Defender after
Section 'Defender after'
try {
    $t = Get-Date
    Start-MpScan -ScanType CustomScan -ScanPath $work -ErrorAction Stop
    "custom scan of $work completed in $([int]((Get-Date) - $t).TotalSeconds) s" | Tee-Object -FilePath "$Results\defender-scan.txt" | Out-Host
} catch { "Start-MpScan failed: $_" | Tee-Object -FilePath "$Results\defender-scan.txt" | Out-Host }
$def2 = Defender-Status 'after'
try {
    Get-MpThreatDetection -ErrorAction Stop | Select-Object ThreatID, InitialDetectionTime, Resources | Format-List | Out-String | Tee-Object -FilePath "$Results\defender-detections.txt" | Out-Host
} catch { "Get-MpThreatDetection: $_" | Out-File "$Results\defender-detections.txt" }
$det = if (Test-Path "$Results\defender-detections.txt") { (Get-Content "$Results\defender-detections.txt" -Raw).Trim() } else { '' }
$defStatus = if ($defOn -and $g1on) { 'PASS' } elseif ($g1on -and -not $defOn) { 'NOT-RUN' } else { 'FAIL' }
Verdict 'Works with Defender on' $defStatus "as found: $defAsFound; forced on: $defForced; detections after: $(if ($det) { 'see defender-detections.txt' } else { 'none' }). Defender on a real desktop is NOT-RUN (manual)"

# ---------------------------------------------------------------- cleanup + summary
Section 'cleanup'
Stop-Process -Id $srv1.Id, $srv2.Id -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 1
# Error shapes the M1.D5 launcher has to map: the socket file outlives a killed server (stale), or never existed.
$stale = SpikeT 'stale-connect' @('connect', '--path', $sock)
$missing = SpikeT 'missing-connect' @('connect', '--path', "$runDir\nope.sock")
$staleBind = SpikeT 'stale-bind' @('bindtest', '--path', $sock)
Verdict 'Error shapes (info)' 'INFO' ("stale file connect: " + (($stale.Out -split "`n" | Select-String 'RESULT') -join '') + " | missing file connect: " + (($missing.Out -split "`n" | Select-String 'RESULT') -join '') + " | bind over stale file: " + (($staleBind.Out -split "`n" | Select-String 'RESULT') -join ''))
& net user $u2 /delete 2>&1 | Out-Host
Remove-Item "$localAppData\zk-s6-sim" -Recurse -Force -ErrorAction SilentlyContinue

$md = @('| Item | Verdict | Detail |', '|---|---|---') + $verdicts
$md += ''
$md += '| run | chunk args | verdict | elapsed s | payload MiB/s each way / both ways |'
$md += '|---|---|---|---|---|'
$md += ($echoRows | ForEach-Object { "| $_ |" })
$md | Out-File "$Results\verdicts.md" -Encoding utf8
$md | Out-Host
if ($env:GITHUB_STEP_SUMMARY) { $md | Out-File $env:GITHUB_STEP_SUMMARY -Append -Encoding utf8 }
if ($anyFail) { exit 1 }
exit 0
