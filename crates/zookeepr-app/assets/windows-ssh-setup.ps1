# Lets your other computers connect to this Windows PC over SSH. It installs Windows' own OpenSSH server where that is missing,
# starts it now and with Windows, and lets in the key below, if there is one. Run it in PowerShell as administrator.
# After it, every account of this PC that has a password can sign in from your private networks, and the key opens every
# administrator account of this PC.
# To undo it: Stop-Service sshd; Set-Service sshd -StartupType Disabled
# and take the key out of C:\ProgramData\ssh\administrators_authorized_keys
& {
    $ErrorActionPreference = 'Stop'
    $key = '{key}'
    $me = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Start PowerShell as administrator and paste this again.' }
    if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) {
        Write-Host 'Installing the OpenSSH server. This can take 15 minutes.'
        Add-WindowsCapability -Online -Name 'OpenSSH.Server~~~~0.0.1.0' | Out-Null
    }
    # Where it starts with Windows already, somebody set it up, and who may reach it stays as it is.
    $new = (Get-Service sshd).StartType -ne 'Automatic'
    Set-Service sshd -StartupType Automatic
    Start-Service sshd
    if ($key) {
        $keys = "$env:ProgramData\ssh\administrators_authorized_keys"
        $had = if (Test-Path $keys) { [IO.File]::ReadAllText($keys) } else { '' }
        if (-not $had.Contains($key)) { [IO.File]::WriteAllText($keys, "$had`n$key`n") }
        icacls $keys /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F' | Out-Null
        if ($LASTEXITCODE) { throw "The rights of $keys could not be set." }
        icacls $keys /setowner '*S-1-5-32-544' | Out-Null
        if ($LASTEXITCODE) { throw "The owner of $keys could not be set." }
    }
    $name = 'OpenSSH-Server-In-TCP'
    $rule = Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
    if ($new -and $rule -and "$($rule.Profile)" -ne 'Private') {
        Set-NetFirewallRule -Name $name -Profile Private
        Write-Host "The firewall rule $name now lets others in from private networks only."
        $rule = Get-NetFirewallRule -Name $name
    }
    Write-Host 'This PC now takes sign-ins over the network:'
    Write-Host '- with the password of every account of this PC that has one'
    if ($key) { Write-Host '- with your key, as every administrator of this PC' }
    if ($rule) { Write-Host "- through the firewall rule $name, for these networks: $($rule.Profile)" }
    else { Write-Host "- if the firewall lets them in: Windows' own rule $name is missing" }
    if ("$($rule.Profile)" -eq 'Private' -and "$((Get-NetConnectionProfile).NetworkCategory)" -notmatch 'Private') {
        Write-Host 'This PC is in no private network now, so nobody gets in. If the network is yours, set it to private in Settings.'
    }
    Write-Host 'Where you run programs that you do not trust, sign in as a user who is no administrator.'
    $mark = "$env:ProgramData\ssh\ssh_host_ed25519_key.pub"
    if (Test-Path $mark) { Write-Host "Your other computer shows this fingerprint when it first connects: $((ssh-keygen -lf $mark).Split(' ')[1])" }
    Write-Host "Ready. Add this server on your other computer: $env:USERNAME@$env:COMPUTERNAME"
}
