# Makes this Windows machine a server that crates/zookeepr-app/tests/ssh_windows.rs signs in to (docs/testing/E2E.md §5.3b):
#   ci/ssh-windows.ps1 <dir>
# Windows' own OpenSSH server, which has to be installed (windows-2025 has it), and two local users that sign in with a key:
# `plain`, and `admin`, who is an administrator. <dir>\config names both, for `ssh -F`; ZOOKEEPR_TEST_SSH_WINDOWS is <dir>.
# It changes the machine for good (users, sshd_config, a service), so it runs in GitHub Actions only.
param([Parameter(Mandatory)][string]$Dir)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'ssh-windows: this changes users and services; it runs in GitHub Actions only' }
$ssh = Join-Path $env:SystemRoot 'System32\OpenSSH'
$data = Join-Path $env:ProgramData 'ssh'
function Invoke-Checked($what, [scriptblock]$run) {
    & $run | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "ssh-windows: $what failed ($LASTEXITCODE)" }
}

New-Item -ItemType Directory -Force $Dir | Out-Null
$Dir = (Resolve-Path -LiteralPath $Dir).Path
$key = Join-Path $Dir 'key'
Invoke-Checked 'ssh-keygen' { & "$ssh\ssh-keygen.exe" -q -t ed25519 -N '""' -f $key }
$me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
Invoke-Checked 'icacls on the key' { icacls $key /inheritance:r /grant "*${me}:F" }

# Every user of `OpenSSH Users` may sign in on Server 2025; older ones have no such group.
$openssh = Get-LocalGroup | Where-Object { $_.Name -eq 'OpenSSH Users' }
foreach ($user in 'zkplain', 'zkadmin') {
    $password = 'Zk!' + [guid]::NewGuid().ToString('N') + 'aA1'
    Invoke-Checked "net user $user" { net user $user $password /add /y }
    if ($openssh) { Add-LocalGroupMember -Group $openssh -Member $user }
}
Add-LocalGroupMember -SID 'S-1-5-32-544' -Member 'zkadmin'

# Started once, it writes its own sshd_config and host keys. Ours goes in front of the first `Match`: the first value counts.
Set-Service sshd -StartupType Manual
Start-Service sshd
$keys = Join-Path $data 'zk_test_keys'
Copy-Item "$key.pub" $keys
Invoke-Checked 'icacls on the keys' { icacls $keys /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F' }
Invoke-Checked 'the owner of the keys' { icacls $keys /setowner '*S-1-5-32-544' }
$config = Join-Path $data 'sshd_config'
$ours = "Match User zkplain,zkadmin`n    AuthorizedKeysFile __PROGRAMDATA__/ssh/zk_test_keys`nMatch all`n"
[IO.File]::WriteAllText($config, "$ours$([IO.File]::ReadAllText($config))")
Restart-Service sshd

$known = (Join-Path $Dir 'known_hosts').Replace('\', '/')
$identity = $key.Replace('\', '/')
$hosts = foreach ($user in 'plain', 'admin') {
    "Host $user", '    HostName 127.0.0.1', "    User zk$user", "    IdentityFile `"$identity`"", '    IdentitiesOnly yes',
    "    UserKnownHostsFile `"$known`"", '    StrictHostKeyChecking accept-new', ''
}
[IO.File]::WriteAllText((Join-Path $Dir 'config'), ($hosts -join "`n"))
foreach ($user in 'plain', 'admin') {
    $said = & "$ssh\ssh.exe" -F "$Dir\config" -o BatchMode=yes $user whoami
    if ($LASTEXITCODE -ne 0) { throw "ssh-windows: $user cannot sign in" }
    Write-Host "ssh-windows: $user is $said"
}
