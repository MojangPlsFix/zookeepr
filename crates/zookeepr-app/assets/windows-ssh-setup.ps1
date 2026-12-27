# Lets your other computers connect to this Windows PC over SSH. It installs Windows' own OpenSSH server where that is missing,
# starts it now and with Windows, and lets in the key below, if there is one. Run it in PowerShell as administrator.
# To undo it: Stop-Service sshd; Set-Service sshd -StartupType Disabled
& {
    $ErrorActionPreference = 'Stop'
    $key = '{key}'
    $me = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Start PowerShell as administrator and paste this again.' }
    if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) {
        Write-Host 'Installing the OpenSSH server. This can take 15 minutes.'
        Add-WindowsCapability -Online -Name 'OpenSSH.Server~~~~0.0.1.0' | Out-Null
    }
    Set-Service sshd -StartupType Automatic
    Start-Service sshd
    if ($key) {
        $keys = "$env:ProgramData\ssh\administrators_authorized_keys"
        if (-not (Test-Path $keys) -or -not [IO.File]::ReadAllText($keys).Contains($key)) { [IO.File]::AppendAllText($keys, "`n$key`n") }
        icacls $keys /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F' | Out-Null
        icacls $keys /setowner '*S-1-5-32-544' | Out-Null
    }
    $rule = Get-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -ErrorAction SilentlyContinue
    if ("$($rule.Profile)" -eq 'Private' -and "$((Get-NetConnectionProfile).NetworkCategory)" -match 'Public') {
        Write-Host 'Windows lets others in on private networks only, and this network is public. If it is yours, set it to private in Settings.'
    }
    Write-Host "Ready. Add this server on your other computer: $env:USERNAME@$env:COMPUTERNAME"
}
