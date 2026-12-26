# Sets up OpenSSH's server and the spike's users. Runs in Windows PowerShell, elevated: on a hosted runner, or in the VM at its
# first sign-in (UAC still off there). -Pub is the client's public key.
param([string]$Pub, [string]$Password, [switch]$Vm, [string]$Log = 'C:\zk\setup.log')
$ProgressPreference = 'SilentlyContinue'
New-Item -ItemType Directory -Force C:\zk, C:\zk\out | Out-Null
icacls C:\zk /grant '*S-1-5-32-545:(OI)(CI)M' | Out-Null
Start-Transcript $Log | Out-Null
function Head($t) { "`n==== $t" }
Head 'system'
Get-CimInstance Win32_OperatingSystem | Format-List Caption, Version, BuildNumber, OSArchitecture, ProductType
Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' | Format-List DisplayVersion, UBR, EditionID, InstallationType
Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System | Format-List EnableLUA, ConsentPromptBehaviorAdmin, FilterAdministratorToken, LocalAccountTokenFilterPolicy
Get-NetConnectionProfile | Format-List Name, NetworkCategory
Get-NetFirewallProfile | Format-Table Name, Enabled, DefaultInboundAction
whoami /user; query user
Get-MpComputerStatus -ErrorAction SilentlyContinue | Format-List AMRunningMode, AntivirusEnabled, RealTimeProtectionEnabled, IsTamperProtected
powercfg /a
Head 'openssh before'
Get-WindowsCapability -Online -Name OpenSSH* | Format-Table Name, State
Get-Service sshd, ssh-agent -ErrorAction SilentlyContinue | Format-Table Name, Status, StartType
Get-NetFirewallRule -Name *ssh* -ErrorAction SilentlyContinue | Format-Table Name, Enabled, Profile, Action
Head 'install'
$t = Get-Date
$cap = Get-WindowsCapability -Online -Name OpenSSH.Server*
if ($cap.State -ne 'Installed') {
    try { Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 -ErrorAction Stop | Format-List } catch { "capability FAILED: $_" }
    "capability took $([int]((Get-Date) - $t).TotalSeconds) s"
}
if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) {
    Head 'fallback: the MSI of GitHub'
    [Net.ServicePointManager]::SecurityProtocol = 'Tls12'
    $rel = Invoke-RestMethod https://api.github.com/repos/PowerShell/Win32-OpenSSH/releases/latest
    $url = ($rel.assets | Where-Object name -like 'OpenSSH-Win64-*.msi').browser_download_url | Select-Object -First 1
    $url
    Invoke-WebRequest $url -OutFile C:\zk\ssh.msi -UseBasicParsing
    Start-Process msiexec -Wait -ArgumentList '/i C:\zk\ssh.msi /qn'
}
Set-Service sshd -StartupType Automatic
Start-Service sshd
Get-Service sshd | Format-Table Name, Status, StartType
Get-CimInstance Win32_Service -Filter "Name='sshd'" | Format-List PathName, StartName
Get-NetFirewallRule -Name *ssh* -ErrorAction SilentlyContinue | Format-Table Name, Enabled, Profile, Action
$exe = (Get-CimInstance Win32_Service -Filter "Name='sshd'").PathName.Trim('"') -replace 'sshd\.exe.*', 'ssh.exe'
cmd /c "`"$exe`" -V 2>&1"
Get-ItemProperty HKLM:\SOFTWARE\OpenSSH -ErrorAction SilentlyContinue
Head 'sshd_config'
Get-Content C:\ProgramData\ssh\sshd_config | Where-Object { $_ -and $_ -notmatch '^\s*#' }
$conf = "SyslogFacility LOCAL0`r`nLogLevel DEBUG3`r`n" + (Get-Content C:\ProgramData\ssh\sshd_config -Raw)
if ($conf -notmatch 'PerSourcePenalties' -and (cmd /c "`"$exe`" -V 2>&1") -match '_(9\.[89]|1\d\.)') { $conf = "PerSourcePenalties no`r`n" + $conf }
Set-Content C:\ProgramData\ssh\sshd_config $conf -Encoding ascii
Head 'users'
$sec = ConvertTo-SecureString $Password -AsPlainText -Force
foreach ($u in 'zkuser', 'zkadmin', 'zkfresh') { New-LocalUser $u -Password $sec -PasswordNeverExpires | Out-Null; Add-LocalGroupMember -SID S-1-5-32-545 -Member $u -ErrorAction SilentlyContinue }
Add-LocalGroupMember -SID S-1-5-32-544 -Member zkadmin
Set-Content C:\ProgramData\ssh\administrators_authorized_keys $Pub -Encoding ascii
icacls C:\ProgramData\ssh\administrators_authorized_keys /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F'
$cred = [PSCredential]::new("$env:COMPUTERNAME\zkuser", $sec)
Set-Content C:\zk\key.cmd "@mkdir %USERPROFILE%\.ssh & @echo $Pub> %USERPROFILE%\.ssh\authorized_keys"
Start-Process cmd -Credential $cred -LoadUserProfile -WorkingDirectory C:\zk -ArgumentList '/c C:\zk\key.cmd' -Wait
Get-ChildItem C:\Users\zkuser\.ssh | Out-String
Restart-Service sshd
Head 'tools'
$csc = "$env:windir\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
$src = Join-Path $PSScriptRoot 'ctx.cs'
& $csc /nologo /out:C:\zk\ctx.exe /r:System.Management.dll /r:System.Security.dll $src
if ($Vm) {
    Head 'UAC on, as at everybody''s home'
    reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System /v EnableLUA /t REG_DWORD /d 1 /f
}
Stop-Transcript | Out-Null
