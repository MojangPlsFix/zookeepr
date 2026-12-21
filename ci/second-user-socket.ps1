# Manual repro of the one S6 behaviour no automated check covers (AC-WSL-18, docs/spikes/e-uds.md): a second local user
# cannot connect to the core socket. The DACLs themselves are checked by crates/zookeepr/tests/core_windows.rs.
# Run elevated on a throwaway or CI Windows machine (it creates and deletes a local user), with a core running:
#   ci/second-user-socket.ps1 -Socket "$env:LOCALAPPDATA\zookeepr\run\core.sock"
# Passes when that user's connect fails with WSAEACCES (10013).
param([Parameter(Mandatory = $true)][string]$Socket)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath $Socket)) { throw "second-user-socket: no socket at $Socket (start a core first)" }

$user = 'zksecond'
$password = 'Zk!' + [guid]::NewGuid().ToString('N') + 'aA1'
$secret = ConvertTo-SecureString $password -AsPlainText -Force
$work = Join-Path $env:SystemDrive 'zk-second-user'
$result = Join-Path $work 'result.txt'

New-LocalUser -Name $user -Password $secret | Out-Null
try {
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $user
    New-Item -ItemType Directory -Force $work | Out-Null
    icacls $work /grant "${user}:(OI)(CI)M" | Out-Null
    $probe = @"
`$s = [Net.Sockets.Socket]::new('Unix', 'Stream', 'Unspecified')
try { `$s.Connect([Net.Sockets.UnixDomainSocketEndPoint]::new('$($Socket -replace "'", "''")')); 'connected' }
catch [Net.Sockets.SocketException] { "error `$(`$_.Exception.NativeErrorCode)" }
catch { "error `$(`$_.Exception.InnerException.NativeErrorCode)" }
"@
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($probe))
    $credential = [PSCredential]::new("$env:COMPUTERNAME\$user", $secret)
    # pwsh 7: UnixDomainSocketEndPoint is not in Windows PowerShell 5.1.
    Start-Process -FilePath (Get-Command pwsh).Source -Credential $credential -WorkingDirectory $work -Wait `
        -ArgumentList '-NoProfile', '-NonInteractive', '-EncodedCommand', $encoded -RedirectStandardOutput $result
    $said = (Get-Content -LiteralPath $result -Raw).Trim()
    Write-Host "second-user-socket: $said"
    if ($said -ne 'error 10013') { throw "second-user-socket: FAIL, expected 'error 10013' (access denied)" }
    Write-Host 'second-user-socket: ok'
}
finally {
    Remove-LocalUser -Name $user
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
