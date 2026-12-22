# AC-WSL-18 (D45, docs/spikes/e-uds.md): a second local user cannot connect to the core socket. e2e-nightly.yml runs it
# in `e2e-windows-full`, a release gate:
#   ci/second-user-socket.ps1 [-Exe <zookeepr.exe>]     (default: the `just e2e-build` one)
# It creates and deletes a local user, so it needs an elevated shell, and outside GitHub Actions the switch
# -AllowOutsideCi. It starts its own core in an isolated ZOOKEEPR_HOME and stops it by pid.
#
# The home lies in a folder the second user may use, so only the DACL the product puts on its run dir can deny. The
# probe this elevated shell also runs lies where that user may only read; what the user says goes to a folder of its
# own. No other account gets any access. A pass needs all of: the second user cannot open the probe for writing, the
# owner connects to the core before and after (it is alive), the second user connects to a socket beside it that has no
# such DACL (it runs, and may use AF_UNIX there), and its connect to the core fails with WSAEACCES (10013).
param(
    [string]$Exe = 'target\e2e\bin\zookeepr.exe',
    [switch]$AllowOutsideCi
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -and -not $AllowOutsideCi) {
    throw 'second-user-socket: this creates a local user; pass -AllowOutsideCi to run it outside CI'
}
$Exe = (Resolve-Path -LiteralPath $Exe).Path

$user = 'zksecond'
$password = 'Zk!' + [guid]::NewGuid().ToString('N') + 'aA1'
$work = Join-Path $env:SystemDrive 'zk-second-user'
$open = Join-Path $work 'open'
$results = Join-Path $work 'results'
$zkHome = Join-Path $open 'home'
$socket = Join-Path $zkHome 'run\core.sock'
$control = Join-Path $open 'control.sock'
$probe = Join-Path $work 'probe.ps1'
$pwsh = (Get-Command pwsh).Source
if (Test-Path -LiteralPath $work) { throw "second-user-socket: $work exists already; remove it first" }

# Connects to -Socket and writes `connected` or `error <Windows socket error>` to -Out; with -Replace instead, opens
# that file for writing and writes `writable` or `denied`. pwsh 7: Windows PowerShell 5.1 has no UnixDomainSocketEndPoint.
$probeSource = @'
param([string]$Socket, [string]$Out, [string]$Replace)
if ($Replace) {
    try { [IO.File]::Open($Replace, 'Open', 'Write', 'ReadWrite').Dispose(); $said = 'writable' }
    catch [UnauthorizedAccessException] { $said = 'denied' }
    Set-Content -LiteralPath $Out -Value $said
    return
}
$s = [Net.Sockets.Socket]::new('Unix', 'Stream', 'Unspecified')
try { $s.Connect([Net.Sockets.UnixDomainSocketEndPoint]::new($Socket)); $said = 'connected' }
catch {
    $e = $_.Exception
    while ($e -and $e -isnot [Net.Sockets.SocketException]) { $e = $e.InnerException }
    $said = if ($e) { "error $($e.NativeErrorCode)" } else { "error $($_.Exception.Message)" }
}
finally { $s.Dispose() }
Set-Content -LiteralPath $Out -Value $said
'@

function Connect-AsOwner([string]$target) {
    $out = Join-Path $work 'owner.txt'
    & $probe -Socket $target -Out $out
    (Get-Content -LiteralPath $out -Raw).Trim()
}

# Runs the probe as the second user with `-$what $target` and returns what it said.
function Invoke-AsSecondUser([string]$what, [string]$target, [string]$name) {
    $out = Join-Path $results "$name.txt"
    $credential = [PSCredential]::new("$env:COMPUTERNAME\$user", (ConvertTo-SecureString $password -AsPlainText -Force))
    $p = Start-Process -FilePath $pwsh -Credential $credential -WorkingDirectory $work -LoadUserProfile -PassThru `
        -WindowStyle Hidden -ArgumentList '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $probe,
        "-$what", $target, '-Out', $out
    if (-not $p.WaitForExit(60000)) {
        Stop-Process -Id $p.Id -Force
        throw "second-user-socket: the second user's probe of $target did not end within 60 s"
    }
    if (-not (Test-Path -LiteralPath $out)) { throw "second-user-socket: the second user's probe of $target wrote nothing (exit $($p.ExitCode))" }
    (Get-Content -LiteralPath $out -Raw).Trim()
}

function Assert-Said([string]$what, [string]$said, [string]$want) {
    Write-Host "second-user-socket: $what`: $said"
    if ($said -ne $want) { throw "second-user-socket: FAIL, $what`: expected '$want', got '$said'" }
}

net user $user $password /add /y | Out-Null
if ($LASTEXITCODE -ne 0) { throw "second-user-socket: cannot create the user $user (elevated shell?)" }
$core = $null
$listener = $null
$savedHome = $env:ZOOKEEPR_HOME
function Grant([string]$dir, [string[]]$rules) {
    icacls $dir @rules | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "second-user-socket: icacls failed on $dir" }
}
try {
    New-Item -ItemType Directory $work | Out-Null
    # Nothing inherited from the drive's root, which lets every user write: SYSTEM, Administrators and this user own
    # it, the second user reads and runs. Everything below inherits this, except what protects its own DACL.
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    Grant $work '/inheritance:r', '/grant:r', '*S-1-5-18:(OI)(CI)F', '*S-1-5-32-544:(OI)(CI)F', "*${me}:(OI)(CI)F",
        "${env:COMPUTERNAME}\${user}:(OI)(CI)RX"
    # Made before the DACL held, it could be another user's.
    if (Get-ChildItem -LiteralPath $work -Force) { throw "second-user-socket: something else wrote into $work" }
    New-Item -ItemType Directory $open, $results | Out-Null
    Grant $open '/grant', "${env:COMPUTERNAME}\${user}:(OI)(CI)F"
    Grant $results '/grant', "${env:COMPUTERNAME}\${user}:(OI)(CI)M"
    Set-Content -LiteralPath $probe -Value $probeSource

    # A hosting zookeepr terminal's variables would point the core at that instance.
    Remove-Item Env:ZOOKEEPR_SOCKET, Env:ZOOKEEPR_TERMINAL_ID, Env:ZOOKEEPR_ENV, Env:ZOOKEEPR_BIN_DIR -ErrorAction SilentlyContinue
    $env:ZOOKEEPR_HOME = $zkHome
    # CI runners are elevated, which the daemon refuses unless allowed (M5.D2).
    $env:ZOOKEEPR_ALLOW_ELEVATED = '1'
    $core = Start-Process -FilePath $Exe -ArgumentList 'core', 'serve' -PassThru -WindowStyle Hidden
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    while ((Connect-AsOwner $socket) -ne 'connected') {
        if ($core.HasExited) { throw "second-user-socket: core serve exited early ($($core.ExitCode))" }
        if ([DateTime]::UtcNow -gt $deadline) { throw "second-user-socket: no core at $socket within 30 s" }
        Start-Sleep -Milliseconds 100
    }
    Write-Host "second-user-socket: core pid $($core.Id), owner connected"

    $listener = [Net.Sockets.Socket]::new('Unix', 'Stream', 'Unspecified')
    $listener.Bind([Net.Sockets.UnixDomainSocketEndPoint]::new($control))
    $listener.Listen(8)
    Assert-Said 'second user, writing the probe' (Invoke-AsSecondUser 'Replace' $probe 'replace') 'denied'
    Assert-Said 'second user, control socket' (Invoke-AsSecondUser 'Socket' $control 'control') 'connected'
    Assert-Said 'second user, core socket' (Invoke-AsSecondUser 'Socket' $socket 'core') 'error 10013'
    Assert-Said 'owner, core socket' (Connect-AsOwner $socket) 'connected'
    Write-Host 'second-user-socket: ok'
}
finally {
    if ($listener) { $listener.Dispose() }
    if ($core -and -not $core.HasExited) {
        Stop-Process -Id $core.Id -Force
        $core.WaitForExit(10000) | Out-Null
    }
    $env:ZOOKEEPR_HOME = $savedHome
    net user $user /delete | Out-Null
    Remove-Item -Recurse -Force -LiteralPath $work -ErrorAction SilentlyContinue
}
