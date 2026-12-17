<#
.SYNOPSIS
    dist/install.ps1 against a fake release zip, natively on Windows (AC-PKG-07 ... AC-PKG-13, AC-PKG-25).

.DESCRIPTION
    Every case runs under a scratch LOCALAPPDATA / APPDATA / TEMP below %TEMP%, with the installer's `-RegistryRoot`
    pointing at a scratch HKCU subkey, so the real profile, PATH and Run entries are never touched. The release is a
    zip of stub executables (compiled with the .NET Framework csc.exe). The installer runs as a child process under
    every shell found (powershell.exe 5.1 and pwsh 7). Everything it creates is removed at the end, including the
    processes it started (found by their exact image path inside the scratch directory).

    The case `start_apps_real_menu` is opt-in (-RealStartMenu): it uses the real Start menu (an install into a scratch
    directory, then an uninstall) to check that `Get-StartApps` reports the AUMID.

    Run: pwsh ci/tests/install_ps1.ps1 [-Shell powershell.exe,pwsh.exe] [-Case name,...] [-RealStartMenu]
    (`just installers-check`)
#>
[CmdletBinding()]
param(
    [string[]]$Shell,
    [string[]]$Case,
    [switch]$RealStartMenu
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$installer = Join-Path $root 'dist\install.ps1'
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('zk-install-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$regBase = 'HKCU:\Software\ZkInstallTest-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
$failed = New-Object System.Collections.Generic.List[string]
$saved = @{}
foreach ($v in 'LOCALAPPDATA', 'APPDATA', 'TEMP', 'TMP', 'ZK_STUB_LOG') { $saved[$v] = [Environment]::GetEnvironmentVariable($v) }

if (-not $Shell) {
    $Shell = @('powershell.exe')
    if (Get-Command pwsh.exe -ErrorAction SilentlyContinue) { $Shell += 'pwsh.exe' }
}

function Fail-Check([string]$Message) { $script:failed.Add("${script:currentShell}/${script:currentCase}: $Message"); Write-Host "  FAIL: $Message" -ForegroundColor Red }
function Check($Condition, [string]$Message) { if (-not $Condition) { Fail-Check $Message } }

# ---- fake release ------------------------------------------------------------------------------------------------------

$stubSource = @'
using System;
using System.Diagnostics;
using System.IO;
using System.Threading;
class Stub {
    static int Main(string[] a) {
        string me = Process.GetCurrentProcess().MainModule.FileName;
        string log = Environment.GetEnvironmentVariable("ZK_STUB_LOG");
        if (!string.IsNullOrEmpty(log)) File.AppendAllText(log, Path.GetFileName(me) + " " + string.Join(" ", a) + "\n");
        if (a.Length > 0 && a[0] == "--version") { Console.WriteLine("zookeepr 0.0.1"); return 0; }
        if (a.Length > 0 && a[0] == "core") return 0;
        Thread.Sleep(120000);
        return 0;
    }
}
'@

function New-Stub([string]$To) {
    $src = Join-Path $scratch 'stub.cs'
    Set-Content -LiteralPath $src -Value $stubSource -Encoding ASCII
    $csc = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    if (-not (Test-Path $csc)) { throw "csc.exe not found at $csc" }
    & $csc /nologo /target:exe "/out:$To" $src | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'csc failed' }
}

$script:stubExe = $null

# A release folder + zip + SHA256SUMS in $Dir; $Label lands in VERSION.txt, $Extra is an extra file in the zip.
function New-Release([string]$Dir, [string]$Label = 'v1', [string]$Extra = $null) {
    $tree = Join-Path $Dir 'tree'
    New-Item -ItemType Directory -Path $tree -Force | Out-Null
    foreach ($d in 'conpty\x64', 'linux', 'icons', 'licenses') { New-Item -ItemType Directory -Path (Join-Path $tree $d) -Force | Out-Null }
    Copy-Item $script:stubExe (Join-Path $tree 'zookeepr-app.exe')
    Copy-Item $script:stubExe (Join-Path $tree 'zookeepr.exe')
    foreach ($f in 'ghostty-vt.dll', 'conpty\conpty.dll', 'conpty\x64\OpenConsole.exe', 'linux\zookeepr', 'icons\zookeepr.ico',
                   'icons\tray-dark.png', 'icons\tray-light.png', 'icons\zookeepr-toast.png', 'LICENSE', 'THIRD-PARTY-NOTICES', 'licenses\MIT.txt') {
        Set-Content -LiteralPath (Join-Path $tree $f) -Value "fake $f" -Encoding ASCII
    }
    Set-Content -LiteralPath (Join-Path $tree 'VERSION.txt') -Value $Label -Encoding ASCII
    if ($Extra) { Set-Content -LiteralPath (Join-Path $tree $Extra) -Value 'extra' -Encoding ASCII }
    Copy-Item $installer (Join-Path $tree 'install.ps1')
    $zip = Join-Path $Dir 'zookeepr-0.0.1-windows-x86_64.zip'
    Remove-Item $zip -ErrorAction SilentlyContinue
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($tree, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
    $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    Set-Content -LiteralPath (Join-Path $Dir 'SHA256SUMS') -Value "$hash  $(Split-Path -Leaf $zip)" -Encoding ASCII
    [pscustomobject]@{ Dir = $Dir; Tree = $tree; Zip = $zip; Sums = Join-Path $Dir 'SHA256SUMS' }
}

function Tamper([string]$File) {
    $b = [IO.File]::ReadAllBytes($File)
    $b[[int]($b.Length / 2)] = $b[[int]($b.Length / 2)] -bxor 0xFF
    [IO.File]::WriteAllBytes($File, $b)
}

# ---- sandbox -----------------------------------------------------------------------------------------------------------

function New-Sandbox([string]$Name) {
    $s = Join-Path $scratch $Name
    foreach ($d in 'Local', 'Roaming', 'Temp') { New-Item -ItemType Directory -Path (Join-Path $s $d) -Force | Out-Null }
    $reg = "$regBase\$Name"
    New-Item -Path "$reg\Environment" -Force | Out-Null
    Set-ItemProperty -LiteralPath "$reg\Environment" -Name Path -Value 'C:\zk-a;%USERPROFILE%\zk-bin;C:\zk-b' -Type ExpandString
    New-Item -Path "$reg\Software\Microsoft\Windows\CurrentVersion\Run" -Force | Out-Null
    $env:LOCALAPPDATA = Join-Path $s 'Local'
    $env:APPDATA = Join-Path $s 'Roaming'
    $env:TEMP = $env:TMP = Join-Path $s 'Temp'
    $env:ZK_STUB_LOG = Join-Path $s 'stub.log'
    $script:sb = [pscustomobject]@{
        Root = $s; Reg = $reg
        Install = Join-Path $s 'Local\Programs\zookeepr'
        Lnk = Join-Path $s 'Roaming\Microsoft\Windows\Start Menu\Programs\zookeepr.lnk'
        Data = Join-Path $s 'Roaming\zookeepr'; LocalData = Join-Path $s 'Local\zookeepr'
        Log = $env:ZK_STUB_LOG
    }
    $script:sb
}

# Runs the installer in a child shell; returns Code and Out (stdout + stderr).
function Invoke-Installer([string[]]$Arguments, [string]$Script = $installer) {
    $out = Join-Path $script:sb.Root 'out.txt'; $err = Join-Path $script:sb.Root 'err.txt'
    $argList = @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Script) + $Arguments + @('-RegistryRoot', $script:sb.Reg) |
        ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }
    # No -Wait: it also waits for descendants, and the installer starts the (long-running) app.
    $p = Start-Process -FilePath $script:currentShell -ArgumentList $argList -PassThru -NoNewWindow `
        -RedirectStandardOutput $out -RedirectStandardError $err
    $null = $p.Handle          # keeps the exit code readable (Windows PowerShell 5.1)
    $p.WaitForExit()
    [pscustomobject]@{ Code = $p.ExitCode; Out = ((Get-Content $out -Raw -ErrorAction SilentlyContinue) + (Get-Content $err -Raw -ErrorAction SilentlyContinue)) }
}

function Get-Snapshot([string]$Dir, [string[]]$Exclude = @()) {
    if (-not (Test-Path $Dir)) { return @() }
    Get-ChildItem -LiteralPath $Dir -Recurse -Force | ForEach-Object {
        $rel = $_.FullName.Substring($Dir.Length)
        if ($Exclude | Where-Object { $rel.StartsWith($_, [StringComparison]::OrdinalIgnoreCase) }) { return }
        if ($_.PSIsContainer) { "D $rel" } else { "F $rel $($_.Length) $((Get-FileHash $_.FullName -Algorithm SHA256).Hash)" }
    } | Sort-Object
}

function Get-RegPath { $k = Get-Item "$($script:sb.Reg)\Environment"; [pscustomobject]@{ Value = $k.GetValue('Path', $null, 'DoNotExpandEnvironmentNames'); Kind = $k.GetValueKind('Path') } }

function Stop-Scratch {
    # Only processes whose image is inside the scratch directory (exact path prefix), never by name alone.
    Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -and $_.Path.StartsWith($scratch, [StringComparison]::OrdinalIgnoreCase) } catch { $false } } |
        ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch {} }
}

function Start-Stub([string]$Exe) {
    $p = Start-Process -FilePath $Exe -ArgumentList '--wait' -PassThru -WindowStyle Hidden
    Start-Sleep -Milliseconds 300
    $p
}

# ---- cases -------------------------------------------------------------------------------------------------------------

function case_rejects_checksum_mismatch {
    $sb = New-Sandbox 'checksum'
    $r1 = New-Release (Join-Path $sb.Root 'rel1') 'v1'
    # Fresh install of a tampered zip: nothing appears.
    Tamper $r1.Zip
    $before = Get-Snapshot $sb.Root @('\out.txt', '\err.txt', '\rel1')
    $r = Invoke-Installer @('-Archive', $r1.Zip, '-NoLaunch')
    Check ($r.Code -ne 0) 'exit code is 0 for a tampered zip'
    Check ($r.Out -match 'SHA256') "message names no SHA256: $($r.Out)"
    Check (-not (Test-Path $sb.Install)) 'install dir exists'
    Check (-not (Test-Path $sb.Lnk)) 'shortcut exists'
    Check (-not (Compare-Object $before (Get-Snapshot $sb.Root @('\out.txt', '\err.txt', '\rel1')))) 'files changed under the sandbox'
    # An upgrade with a tampered zip leaves the installed version as it was.
    $r2 = New-Release (Join-Path $sb.Root 'rel2') 'v2'
    $i = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch'); Check ($i.Code -eq 0) "install failed: $($i.Out)"
    $snap = Get-Snapshot $sb.Install
    $r3 = New-Release (Join-Path $sb.Root 'rel3') 'v3'; Tamper $r3.Zip
    $r = Invoke-Installer @('-Archive', $r3.Zip, '-NoLaunch')
    Check ($r.Code -ne 0 -and $r.Out -match 'SHA256') 'tampered upgrade accepted'
    Check (-not (Compare-Object $snap (Get-Snapshot $sb.Install))) 'tampered upgrade changed the install'
    # No entry for the zip, or no SHA256SUMS at all, also refuse.
    Set-Content $r2.Sums '' -Encoding ASCII
    $r = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch'); Check ($r.Code -ne 0) 'accepted a zip with no SHA256SUMS entry'
    Remove-Item $r2.Sums
    $r = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch'); Check ($r.Code -ne 0) 'accepted a zip without SHA256SUMS'
}

function case_per_user_layout_only {
    $sb = New-Sandbox 'layout'
    $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
    $excl = @('\out.txt', '\err.txt', '\rel', '\stub.log')
    $before = Get-Snapshot $sb.Root ($excl + @('\Local\Microsoft'))
    $envBefore = Get-RegPath
    $r = Invoke-Installer @('-Archive', $rel.Zip)          # launches the stub app
    Check ($r.Code -eq 0) "install failed: $($r.Out)"
    # Exactly the zip's files, and nothing else was written outside the install dir and the shortcut.
    $want = Get-ChildItem $rel.Tree -Recurse -File | ForEach-Object { $_.FullName.Substring($rel.Tree.Length) } | Sort-Object
    $got = Get-ChildItem $sb.Install -Recurse -File | ForEach-Object { $_.FullName.Substring($sb.Install.Length) } | Sort-Object
    Check (-not (Compare-Object $want $got)) "installed files differ from the zip: $((Compare-Object $want $got | Out-String))"
    # \Local\Microsoft: Windows' own per-profile caches, which appear when a shell is started with a new LOCALAPPDATA.
    $after = Get-Snapshot $sb.Root ($excl + @('\Local\Programs', '\Roaming\Microsoft', '\Local\Microsoft'))
    $added = Compare-Object $before $after
    Check (-not $added) "files outside the install dir changed: $($added | Out-String)"
    Check (((Get-ChildItem (Join-Path $sb.Root 'Local') -Force | Where-Object Name -ne 'Microsoft' | Select-Object -Expand Name) -join ',') -eq 'Programs') 'something besides Programs under LOCALAPPDATA'
    Check ((Get-ChildItem (Join-Path $sb.Root 'Temp') -Force).Count -eq 0) 'temp files left behind'
    Check (Test-Path $sb.Lnk) 'no Start-menu shortcut'
    $envAfter = Get-RegPath
    Check ($envAfter.Value -ceq $envBefore.Value -and $envAfter.Kind -eq $envBefore.Kind) 'PATH changed without -AddToPath'
    # It launched zookeepr-app.exe from the install dir.
    $deadline = (Get-Date).AddSeconds(10)
    while (-not (Test-Path $sb.Log) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
    Check ((Test-Path $sb.Log) -and (Get-Content $sb.Log -Raw) -match 'zookeepr-app.exe') 'the app was not launched'
    Check (@(Get-Process -Name zookeepr-app -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -eq (Join-Path $sb.Install 'zookeepr-app.exe') } catch { $false } }).Count -eq 1) 'no app process from the install dir'
    Stop-Scratch
    # -NoLaunch launches nothing.
    Remove-Item $sb.Log -ErrorAction SilentlyContinue
    $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Check ($r.Code -eq 0) "reinstall failed: $($r.Out)"
    Start-Sleep -Milliseconds 500
    Check (-not (Test-Path $sb.Log)) '-NoLaunch started the app'
}

function case_start_menu_shortcut_aumid {
    $sb = New-Sandbox 'shortcut'
    $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
    $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Check ($r.Code -eq 0) "install failed: $($r.Out)"
    Check (Test-Path $sb.Lnk) 'no shortcut'
    # Read it back in a fresh process: the shell link's target, icon, directory and AppUserModel.ID.
    $probe = Join-Path $sb.Root 'probe.ps1'
    @"
param([string]`$RegistryRoot)
. '$installer' -RegistryRoot `$RegistryRoot
`$sh = New-Object -ComObject WScript.Shell
`$l = `$sh.CreateShortcut('$($sb.Lnk)')
"target=`$(`$l.TargetPath)"
"icon=`$(`$l.IconLocation)"
"dir=`$(`$l.WorkingDirectory)"
"aumid=`$([Zookeepr.Install.Native]::ReadAumid('$($sb.Lnk)'))"
"@ | Set-Content $probe -Encoding ASCII
    $p = Invoke-Installer @() $probe
    $facts = @{}; foreach ($line in ($p.Out -split "`r?`n")) { if ($line -match '^(target|icon|dir|aumid)=(.*)$') { $facts[$Matches[1]] = $Matches[2] } }
    Check ($facts['target'] -ieq (Join-Path $sb.Install 'zookeepr-app.exe')) "target is $($facts['target'])"
    Check ($facts['icon'] -ieq ((Join-Path $sb.Install 'icons\zookeepr.ico') + ',0')) "icon is $($facts['icon'])"
    Check ($facts['dir'] -ieq $sb.Install) "working dir is $($facts['dir'])"
    Check ($facts['aumid'] -ceq 'zookeepr.app') "AUMID is '$($facts['aumid'])'"
    # The id equals the constant the app raises its toasts under.
    $src = Get-Content (Join-Path $root 'crates\zookeepr-app\src\vm\attention.rs') -Raw
    Check ($src -match 'pub const AUMID: &str = "zookeepr\.app";') 'the app AUMID constant is not zookeepr.app'
}

function case_start_apps_real_menu {
    if (-not $RealStartMenu) { Write-Host '  skipped (-RealStartMenu)'; return }
    $sb = New-Sandbox 'startapps'
    $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
    $realMenu = Join-Path ([Environment]::GetFolderPath('StartMenu')) 'Programs'
    $lnk = Join-Path $realMenu 'zookeepr.lnk'
    Check (-not (Test-Path $lnk)) "a real $lnk exists already; not touching it"
    if (Test-Path $lnk) { return }
    try {
        $inst = Join-Path $sb.Root 'Local\Programs\zookeepr'
        $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch', '-InstallDir', $inst, '-StartMenuDir', $realMenu); Check ($r.Code -eq 0) "install failed: $($r.Out)"
        # Get-StartApps is a Windows PowerShell cmdlet (it is not in pwsh 7); the shell's index may lag the new file.
        $app = $null
        for ($i = 0; $i -lt 40 -and -not $app; $i++) {
            $app = & powershell.exe -NoLogo -NoProfile -Command "Get-StartApps zookeepr | Where-Object Name -eq 'zookeepr' | ForEach-Object { `$_.AppID }" | Select-Object -First 1
            if (-not $app) { Start-Sleep -Milliseconds 500 }
        }
        Check ($app -ceq 'zookeepr.app') "Get-StartApps AppID is '$app'"
    } finally {
        $r = Invoke-Installer @('-Uninstall', '-InstallDir', $inst, '-StartMenuDir', $realMenu); Check ($r.Code -eq 0) "uninstall failed: $($r.Out)"
        Check (-not (Test-Path $lnk)) 'real shortcut left behind'
    }
}

function case_refuses_while_app_running_tolerates_core {
    $sb = New-Sandbox 'running'
    $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
    $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Check ($r.Code -eq 0) "install failed: $($r.Out)"
    # A native core runs from its own versioned directory.
    $coreDir = Join-Path $sb.LocalData 'core\0.0.1-abcd1234'
    New-Item -ItemType Directory $coreDir -Force | Out-Null
    Copy-Item $script:stubExe (Join-Path $coreDir 'zookeepr.exe')
    $core = Start-Stub (Join-Path $coreDir 'zookeepr.exe')
    $app = Start-Stub (Join-Path $sb.Install 'zookeepr-app.exe')
    try {
        $snap = Get-Snapshot $sb.Install
        $r2 = New-Release (Join-Path $sb.Root 'rel2') 'v2'
        $r = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch')
        Check ($r.Code -ne 0) 'installed over a running app'
        Check ($r.Out -match 'zookeepr-app\.exe is running') "message does not name the app: $($r.Out)"
        Check (-not (Compare-Object $snap (Get-Snapshot $sb.Install))) 'a refused install changed files'
        $r = Invoke-Installer @('-Uninstall')
        Check ($r.Code -ne 0 -and $r.Out -match 'zookeepr-app\.exe is running') 'uninstall was not refused'
        Check (Test-Path $sb.Install) 'a refused uninstall removed files'
        $app.Kill(); $app.WaitForExit(5000) | Out-Null
        $r = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch')
        Check ($r.Code -eq 0) "install with only a core running failed: $($r.Out)"
        Check ((Get-Content (Join-Path $sb.Install 'VERSION.txt') -Raw).Trim() -eq 'v2') 'not upgraded'
        Check (-not $core.HasExited) 'the core was stopped'
    } finally { foreach ($p in $core, $app) { try { if (-not $p.HasExited) { $p.Kill() } } catch {} } }
}

function case_path_opt_in_idempotent {
    $sb = New-Sandbox 'path'
    $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
    $seed = Get-RegPath
    $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Check ($r.Code -eq 0) "install failed: $($r.Out)"
    $now = Get-RegPath
    Check ($now.Value -ceq $seed.Value -and $now.Kind -eq $seed.Kind) 'PATH changed without -AddToPath'
    foreach ($i in 1, 2) {
        $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch', '-AddToPath'); Check ($r.Code -eq 0) "install -AddToPath #$i failed: $($r.Out)"
    }
    $now = Get-RegPath
    $entries = @($now.Value -split ';')
    Check (@($entries | Where-Object { $_ -ieq $sb.Install }).Count -eq 1) "install dir is not on PATH exactly once: $($now.Value)"
    Check ($entries[0] -eq 'C:\zk-a' -and $entries[1] -eq '%USERPROFILE%\zk-bin' -and $entries[2] -eq 'C:\zk-b') "other entries disturbed: $($now.Value)"
    Check ($now.Kind -eq 'ExpandString') "PATH kind became $($now.Kind)"
    $r = Invoke-Installer @('-Uninstall'); Check ($r.Code -eq 0) "uninstall failed: $($r.Out)"
    $now = Get-RegPath
    Check ($now.Value -ceq $seed.Value -and $now.Kind -eq $seed.Kind) "uninstall did not restore PATH: $($now.Value)"
}

function case_default_install_not_on_path {
    $sb = New-Sandbox 'notonpath'
    $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
    $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Check ($r.Code -eq 0) "install failed: $($r.Out)"
    # A new cmd takes the user PATH from this registry value: with the install dir absent, zookeepr is not found.
    $userPath = [Environment]::ExpandEnvironmentVariables((Get-RegPath).Value)
    $found = & cmd.exe /d /c "set PATH=$userPath&& %SystemRoot%\System32\where.exe zookeepr 2>nul"
    Check ($LASTEXITCODE -ne 0) "where.exe found zookeepr: $found"
}

function case_uninstall_keeps_data_unless_purge {
    $sb = New-Sandbox 'uninstall'
    $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
    $runKey = "$($sb.Reg)\Software\Microsoft\Windows\CurrentVersion\Run"
    $aumidKey = "$($sb.Reg)\Software\Classes\AppUserModelId\zookeepr.app"
    $seedPath = Get-RegPath
    function Prepare {
        $i = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch', '-AddToPath'); Check ($i.Code -eq 0) "install failed: $($i.Out)"
        New-Item -ItemType Directory (Join-Path $sb.Data 'x') -Force | Out-Null
        Set-Content (Join-Path $sb.Data 'config.toml') 'a=1' -Encoding ASCII
        New-Item -ItemType Directory (Join-Path $sb.LocalData 'core\0.0.1-abcd1234') -Force | Out-Null
        Set-Content (Join-Path $sb.LocalData 'workspace.json') '{}' -Encoding ASCII
        Set-ItemProperty -LiteralPath $runKey -Name zookeepr -Value ('"' + (Join-Path $sb.Install 'zookeepr-app.exe') + '" --background')
        New-Item $aumidKey -Force | Out-Null
        Set-ItemProperty -LiteralPath $aumidKey -Name IconUri -Value (Join-Path $sb.Install 'icons\zookeepr-toast.png')
    }
    Prepare
    $r = Invoke-Installer @('-Uninstall'); Check ($r.Code -eq 0) "uninstall failed: $($r.Out)"
    Check (-not (Test-Path $sb.Install)) 'install dir left'
    Check (-not (Test-Path $sb.Lnk)) 'shortcut left'
    Check (-not (Get-ItemProperty -LiteralPath $runKey -Name zookeepr -ErrorAction SilentlyContinue)) 'Run value left'
    Check (-not (Test-Path $aumidKey)) 'toast registration left'
    $now = Get-RegPath; Check ($now.Value -ceq $seedPath.Value) "PATH not restored: $($now.Value)"
    Check ((Test-Path (Join-Path $sb.Data 'config.toml')) -and (Test-Path (Join-Path $sb.LocalData 'workspace.json')) -and (Test-Path (Join-Path $sb.LocalData 'core\0.0.1-abcd1234'))) 'uninstall removed data'
    # A Run value that starts something else is not ours to delete.
    Set-ItemProperty -LiteralPath $runKey -Name zookeepr -Value 'C:\elsewhere\zookeepr-app.exe --background'
    $r = Invoke-Installer @('-Uninstall'); Check ($r.Code -eq 0) "second uninstall failed: $($r.Out)"
    Check ([bool](Get-ItemProperty -LiteralPath $runKey -Name zookeepr -ErrorAction SilentlyContinue)) 'a foreign Run value was removed'
    Remove-ItemProperty -LiteralPath $runKey -Name zookeepr
    # -Purge: stops the core first, then removes the data too.
    Prepare
    Remove-Item $sb.Log -ErrorAction SilentlyContinue
    $r = Invoke-Installer @('-Uninstall', '-Purge'); Check ($r.Code -eq 0) "purge failed: $($r.Out)"
    Check ((Test-Path $sb.Log) -and ((Get-Content $sb.Log -Raw) -match 'zookeepr\.exe core stop')) '-Purge did not run `zookeepr.exe core stop`'
    Check (-not (Test-Path $sb.Data) -and -not (Test-Path $sb.LocalData)) 'purge left data'
    Check (-not (Test-Path $sb.Install) -and -not (Test-Path $sb.Lnk)) 'purge left the install'
    $r = Invoke-Installer @('-Purge'); Check ($r.Code -ne 0) '-Purge without -Uninstall was accepted'
}

function case_upgrade_replaces_tree {
    $sb = New-Sandbox 'upgrade'
    $r1 = New-Release (Join-Path $sb.Root 'rel1') 'v1' 'stale.txt'
    $r2 = New-Release (Join-Path $sb.Root 'rel2') 'v2'
    foreach ($r in $r1, $r2) { $i = Invoke-Installer @('-Archive', $r.Zip, '-NoLaunch'); Check ($i.Code -eq 0) "install failed: $($i.Out)" }
    Check ((Get-Content (Join-Path $sb.Install 'VERSION.txt') -Raw).Trim() -eq 'v2') 'not upgraded'
    Check (-not (Test-Path (Join-Path $sb.Install 'stale.txt'))) 'a file the new release dropped is still there'
    Check (-not (Test-Path "$($sb.Install).old") -and -not (Test-Path "$($sb.Install).new")) 'a staging or backup dir was left'
}

function case_sources_extracted_folder_and_download {
    $sb = New-Sandbox 'sources'
    $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
    # An unzipped folder beside nothing: installs it, saying nothing was verified.
    $folder = Join-Path $sb.Root 'unzipped\zookeepr-0.0.1-windows-x86_64'
    New-Item -ItemType Directory (Split-Path -Parent $folder) -Force | Out-Null
    Copy-Item $rel.Tree $folder -Recurse
    $r = Invoke-Installer @('-NoLaunch') (Join-Path $folder 'install.ps1')
    Check ($r.Code -eq 0 -and $r.Out -match 'without a checksum') "extracted-folder install: $($r.Code) $($r.Out)"
    Check (Test-Path (Join-Path $sb.Install 'zookeepr-app.exe')) 'extracted folder not installed'
    $null = Invoke-Installer @('-Uninstall')
    # With <folder>.zip and SHA256SUMS beside the folder, the zip is verified and installed instead: tampered, it refuses.
    Copy-Item $rel.Zip ((Split-Path -Parent $folder) + '\zookeepr-0.0.1-windows-x86_64.zip')
    Copy-Item $rel.Sums (Split-Path -Parent $folder)
    $r = Invoke-Installer @('-NoLaunch') (Join-Path $folder 'install.ps1')
    Check ($r.Code -eq 0 -and $r.Out -match 'SHA256 ok') "verified install from beside the folder: $($r.Out)"
    $null = Invoke-Installer @('-Uninstall')
    Tamper ((Split-Path -Parent $folder) + '\zookeepr-0.0.1-windows-x86_64.zip')
    $r = Invoke-Installer @('-NoLaunch') (Join-Path $folder 'install.ps1')
    Check ($r.Code -ne 0 -and $r.Out -match 'SHA256') 'a tampered zip beside the folder was accepted'
    # A zip beside the script.
    $r = Invoke-Installer @('-NoLaunch') (Copy-Item $installer (Join-Path $rel.Dir 'install.ps1') -PassThru).FullName
    Check ($r.Code -eq 0 -and $r.Out -match 'SHA256 ok') "zip beside the script: $($r.Out)"
    $null = Invoke-Installer @('-Uninstall')
    # -Version with a local base directory (downloads the zip and SHA256SUMS).
    $r = Invoke-Installer @('-Version', 'v0.0.1', '-BaseUrl', $rel.Dir, '-NoLaunch')
    Check ($r.Code -eq 0 -and (Test-Path (Join-Path $sb.Install 'zookeepr-app.exe'))) "-Version install: $($r.Out)"
    $null = Invoke-Installer @('-Uninstall')
    Tamper $rel.Zip
    $r = Invoke-Installer @('-Version', '0.0.1', '-BaseUrl', $rel.Dir, '-NoLaunch')
    Check ($r.Code -ne 0 -and $r.Out -match 'SHA256' -and -not (Test-Path $sb.Install)) 'a tampered download was installed'
    # Nothing to install from.
    $empty = Join-Path $sb.Root 'empty'; New-Item -ItemType Directory $empty | Out-Null
    $r = Invoke-Installer @('-NoLaunch') (Copy-Item $installer (Join-Path $empty 'install.ps1') -PassThru).FullName
    Check ($r.Code -ne 0) 'installed from nothing'
}

# ---- run ---------------------------------------------------------------------------------------------------------------

$status = 0
try {
    New-Item -ItemType Directory -Path $scratch -Force | Out-Null
    $script:stubExe = Join-Path $scratch 'stub.exe'
    New-Stub $script:stubExe
    $cases = Get-Command 'case_*' -CommandType Function | ForEach-Object { $_.Name.Substring(5) } | Sort-Object
    if ($Case) { $cases = $cases | Where-Object { $Case -contains $_ } }
    foreach ($sh in $Shell) {
        $script:currentShell = $sh
        foreach ($c in $cases) {
            $script:currentCase = $c
            Write-Host "install_ps1 [$sh]: $c"
            try { & "case_$c" } catch { Fail-Check "threw: $($_.Exception.Message)`n$($_.ScriptStackTrace)" }
            Stop-Scratch
        }
    }
} finally {
    Stop-Scratch
    foreach ($v in $saved.Keys) { [Environment]::SetEnvironmentVariable($v, $saved[$v]) }
    Remove-Item -LiteralPath $regBase -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed.Count -gt 0) {
    $failed | ForEach-Object { Write-Host "install_ps1: FAIL: $_" -ForegroundColor Red }
    exit 1
}
Write-Host "install_ps1: ok ($($Shell -join ', '))"
