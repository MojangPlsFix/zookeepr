# dist/install.ps1 against a fake release zip, natively on Windows (AC-PKG-07, 08, 09, 11, 12, 13, 25, 27, 28, 29, 31, 33).
#
# Pester 3.4 (Windows PowerShell 5.1) and Pester 5 (the windows-2025 runner): assertions are plain `throw`s, and
# state lives in one hashtable, so the file runs the same under both. Run:
#   Invoke-Pester dist/tests/install_ps1.Tests.ps1                      (`just installers-check`)
#
# Every It runs the installer as a child process under each shell found (powershell.exe 5.1 and pwsh 7), in a scratch
# LOCALAPPDATA / APPDATA / TEMP below %TEMP%, with `-RegistryRoot` pointing at a scratch HKCU subkey: the real profile,
# PATH and Run entries are never touched. The release is a zip of stub executables built with the .NET Framework
# csc.exe. Everything is removed at the end, including the processes the tests started (found by their exact image
# path inside the scratch directory). Downloads point at a scratch directory (ZOOKEEPR_RELEASE_URL), and the uninstall's
# wsl.exe is a stub (-Wsl) that lists the distros Ubuntu (a deployed core), docker-desktop (never asked) and Debian
# (none), so no real distro is touched.
#
# `start_menu_shortcut_aumid` also checks `Get-StartApps` against the REAL Start menu (an install into a scratch
# directory with the shortcut in the real folder, removed again) when ZK_INSTALL_TEST_REAL_START_MENU=1 (the CI
# runner is ephemeral; set it locally only if you accept a shortcut in your Start menu for a few seconds).

Describe 'install.ps1' {
    BeforeAll {
        $ctx = @{}
        $ctx.Root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
        $ctx.Installer = Join-Path $ctx.Root 'dist\install.ps1'
        $ctx.Scratch = Join-Path ([IO.Path]::GetTempPath()) ('zk-install-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
        $ctx.RegBase = 'HKCU:\Software\ZkInstallTest-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
        $ctx.Shells = @('powershell.exe')
        if (Get-Command pwsh.exe -ErrorAction SilentlyContinue) { $ctx.Shells += 'pwsh.exe' }
        New-Item -ItemType Directory -Path $ctx.Scratch -Force | Out-Null
        Add-Type -AssemblyName System.IO.Compression.FileSystem

        function Assert-True($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }

        # ---- fake release -------------------------------------------------------------------------------------------
        $ctx.StubSource = @'
using System;
using System.Diagnostics;
using System.IO;
using System.Threading;
class Stub {
    static int Main(string[] a) {
        string me = Process.GetCurrentProcess().MainModule.FileName;
        string name = Path.GetFileName(me);
        string log = Environment.GetEnvironmentVariable("ZK_STUB_LOG");
        string line = name + " " + string.Join(" ", a);
        // The instance a native zookeepr process would reach.
        foreach (string v in new[] { "ZOOKEEPR_SOCKET", "ZOOKEEPR_TERMINAL_ID", "ZOOKEEPR_ENV", "ZOOKEEPR_BIN_DIR",
                                     "ZOOKEEPR_HOME", "ZOOKEEPR_STATE_DIR" }) {
            string value = Environment.GetEnvironmentVariable(v);
            if (name != "wsl.exe" && !string.IsNullOrEmpty(value)) line += " " + v + "=" + value;
        }
        int code = 0;
        if (name == "wsl.exe") {
            // `wsl -l -q` answers in UTF-16; `-d <distro> --exec /bin/sh -s <mode> <root> <isolated>` reads its script.
            if (a.Length > 0 && a[0] == "-l") {
                byte[] b = System.Text.Encoding.Unicode.GetBytes("Ubuntu\r\ndocker-desktop\r\nDebian\r\n");
                Console.OpenStandardOutput().Write(b, 0, b.Length);
                return 0;
            }
            if (Console.In.ReadToEnd().Contains("agent hooks remove")) line += " +script";
            if (a.Length > 5 && a[1] == "Ubuntu" && a[5] == "stop") code = 3;
        }
        // Every install asks the programs for their version first; the log is for what else runs.
        if (!string.IsNullOrEmpty(log) && !(a.Length > 0 && a[0] == "--version")) File.AppendAllText(log, line + "\n");
        if (name == "wsl.exe") return code;
        // A program of a broken release: one that does not run here, or an app that ends right after its start.
        if (File.Exists(me + ".broken")) { Console.Error.WriteLine("libnew.dll not found"); return 3; }
        if (a.Length == 0 && File.Exists(me + ".crash")) return 3;
        if (a.Length > 0 && a[0] == "--version") { Console.WriteLine("zookeepr 0.0.1"); return 0; }
        // No core, and records this build cannot change (AC-RESUME-07).
        if (a.Length > 0 && a[0] == "core" && Environment.GetEnvironmentVariable("ZK_STUB_STUCK") != null) {
            Console.WriteLine("no core is running (refused)");
            Console.Error.WriteLine("zookeepr core stop: the next start may bring terminals back: too new");
            return 3;
        }
        // A program from before `core stop --no-resume`.
        if (a.Length > 2 && a[2] == "--no-resume" && Environment.GetEnvironmentVariable("ZK_STUB_OLD") != null) return 2;
        if (a.Length > 0 && (a[0] == "core" || a[0] == "agent")) return 0;
        Thread.Sleep(120000);
        return 0;
    }
}
'@
        $src = Join-Path $ctx.Scratch 'stub.cs'
        Set-Content -LiteralPath $src -Value $ctx.StubSource -Encoding ASCII
        $csc = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
        Assert-True (Test-Path $csc) "csc.exe not found at $csc"
        $ctx.Stub = Join-Path $ctx.Scratch 'stub.exe'
        & $csc /nologo /target:exe "/out:$($ctx.Stub)" $src | Out-Null
        Assert-True ($LASTEXITCODE -eq 0) 'csc failed'

        # A release folder + zip + SHA256SUMS in $Dir; $Label lands in VERSION.txt, $Extra is an extra file in the zip,
        # $Script the install.ps1 it bundles.
        function New-Release([string]$Dir, [string]$Label = 'v1', [string]$Extra = $null, [string]$Script = $ctx.Installer) {
            # The zip has one top-level folder named like the zip, with install.ps1 inside beside the payload.
            $tree = Join-Path $Dir 'zookeepr-0.0.1-windows-x86_64'
            foreach ($d in 'conpty\x64', 'linux', 'icons', 'licenses') { New-Item -ItemType Directory -Path (Join-Path $tree $d) -Force | Out-Null }
            Copy-Item $ctx.Stub (Join-Path $tree 'zookeepr-app.exe')
            Copy-Item $ctx.Stub (Join-Path $tree 'zookeepr.exe')
            foreach ($f in 'ghostty-vt.dll', 'conpty\conpty.dll', 'conpty\x64\OpenConsole.exe', 'linux\zookeepr', 'icons\zookeepr.ico',
                           'icons\tray-dark.png', 'icons\tray-light.png', 'icons\zookeepr-toast.png', 'LICENSE', 'THIRD-PARTY-NOTICES', 'licenses\MIT.txt') {
                Set-Content -LiteralPath (Join-Path $tree $f) -Value "fake $f" -Encoding ASCII
            }
            Set-Content -LiteralPath (Join-Path $tree 'VERSION.txt') -Value $Label -Encoding ASCII
            if ($Extra) { Set-Content -LiteralPath (Join-Path $tree $Extra) -Value 'extra' -Encoding ASCII }
            Copy-Item $Script (Join-Path $tree 'install.ps1')
            $zip = Join-Path $Dir 'zookeepr-0.0.1-windows-x86_64.zip'
            Remove-Item $zip -ErrorAction SilentlyContinue
            [IO.Compression.ZipFile]::CreateFromDirectory($tree, $zip, [IO.Compression.CompressionLevel]::Optimal, $true)
            $hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
            Set-Content -LiteralPath (Join-Path $Dir 'SHA256SUMS') -Value "$hash  $(Split-Path -Leaf $zip)" -Encoding ASCII
            @{ Dir = $Dir; Tree = $tree; Zip = $zip; Sums = (Join-Path $Dir 'SHA256SUMS') }
        }

        function Tamper([string]$File) {
            $b = [IO.File]::ReadAllBytes($File)
            $i = [int]($b.Length / 2)
            $b[$i] = $b[$i] -bxor 0xFF
            [IO.File]::WriteAllBytes($File, $b)
        }

        # ---- sandbox ------------------------------------------------------------------------------------------------
        function New-Sandbox([string]$Name) {
            $s = Join-Path $ctx.Scratch $Name
            foreach ($d in 'Local', 'Roaming', 'Temp') { New-Item -ItemType Directory -Path (Join-Path $s $d) -Force | Out-Null }
            $reg = "$($ctx.RegBase)\$Name"
            New-Item -Path "$reg\Environment" -Force | Out-Null
            Set-ItemProperty -LiteralPath "$reg\Environment" -Name Path -Value 'C:\zk-a;%USERPROFILE%\zk-bin;C:\zk-b' -Type ExpandString
            New-Item -Path "$reg\Software\Microsoft\Windows\CurrentVersion\Run" -Force | Out-Null
            $ctx.Sb = @{
                Root = $s; Reg = $reg
                Install = Join-Path $s 'Local\Programs\zookeepr'
                Lnk = Join-Path $s 'Roaming\Microsoft\Windows\Start Menu\Programs\zookeepr.lnk'
                Data = Join-Path $s 'Roaming\zookeepr'; LocalData = Join-Path $s 'Local\zookeepr'
                Log = Join-Path $s 'stub.log'
                Wsl = Join-Path $s 'wsl\wsl.exe'           # absent unless a test puts the stub there
                Uninstall = "$reg\Software\Microsoft\Windows\CurrentVersion\Uninstall\zookeepr"
            }
            $ctx.Sb
        }

        function New-WslStub {
            New-Item -ItemType Directory (Split-Path -Parent $ctx.Sb.Wsl) -Force | Out-Null
            Copy-Item $ctx.Stub $ctx.Sb.Wsl
        }

        # Runs the installer in a child shell under the sandbox's environment; returns Code and Out (stdout + stderr).
        # -Command: $Script is PowerShell text run as is (the one-line install); $Override sets environment variables.
        function Invoke-Installer([string[]]$Arguments, [string]$Script = $ctx.Installer, [hashtable]$Override = @{}, [string]$Command) {
            $sb = $ctx.Sb
            $out = Join-Path $sb.Root 'out.txt'; $err = Join-Path $sb.Root 'err.txt'
            $argList = if ($Command) {
                $file = Join-Path $sb.Root 'command.ps1'
                Set-Content -LiteralPath $file -Value $Command -Encoding ASCII
                @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $file)
            } else {
                @('-NoLogo', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Script) + $Arguments + @('-RegistryRoot', $sb.Reg, '-Wsl', $sb.Wsl)
            }
            $argList = $argList | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }
            $saved = @{}
            $vars = @{ LOCALAPPDATA = (Join-Path $sb.Root 'Local'); APPDATA = (Join-Path $sb.Root 'Roaming'); TEMP = (Join-Path $sb.Root 'Temp')
                       TMP = (Join-Path $sb.Root 'Temp'); ZK_STUB_LOG = $sb.Log
                       # Never the network, never a real instance.
                       ZOOKEEPR_RELEASE_URL = (Join-Path $sb.Root 'no-release'); ZOOKEEPR_VERSION = $null; ZOOKEEPR_HOME = $null
                       ZOOKEEPR_STATE_DIR = $null; ZOOKEEPR_SOCKET = $null; ZOOKEEPR_TERMINAL_ID = $null; ZOOKEEPR_ENV = $null
                       ZOOKEEPR_BIN_DIR = $null
                       # The CI runner is elevated, where the installer starts the app only when this allows it.
                       ZOOKEEPR_ALLOW_ELEVATED = '1'
                       # A pwsh 7 host's module path would stop powershell.exe 5.1 from finding its own modules.
                       PSModulePath = $null }
            foreach ($k in $Override.Keys) { $vars[$k] = $Override[$k] }
            foreach ($k in $vars.Keys) { $saved[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $vars[$k]) }
            try {
                # No -Wait: it also waits for descendants, and the installer starts the (long-running) app.
                $p = Start-Process -FilePath $ctx.Shell -ArgumentList $argList -PassThru -NoNewWindow -RedirectStandardOutput $out -RedirectStandardError $err
                $null = $p.Handle          # keeps the exit code readable (Windows PowerShell 5.1)
                $p.WaitForExit()
            } finally { foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) } }
            @{ Code = $p.ExitCode; Out = ('' + (Get-Content $out -Raw -ErrorAction SilentlyContinue) + (Get-Content $err -Raw -ErrorAction SilentlyContinue)) }
        }

        function Get-Snapshot([string]$Dir, [string[]]$Exclude = @()) {
            if (-not (Test-Path $Dir)) { return @() }
            @(Get-ChildItem -LiteralPath $Dir -Recurse -Force | ForEach-Object {
                $rel = $_.FullName.Substring($Dir.Length)
                if ($Exclude | Where-Object { $rel.StartsWith($_, [StringComparison]::OrdinalIgnoreCase) }) { return }
                if ($_.PSIsContainer) { "D $rel" } else { "F $rel $($_.Length) $((Get-FileHash $_.FullName -Algorithm SHA256).Hash)" }
            } | Sort-Object)
        }

        function Test-SameSnapshot($A, $B) { -not (Compare-Object @($A) @($B)) }

        function Get-RegPath {
            $k = Get-Item "$($ctx.Sb.Reg)\Environment"
            @{ Value = $k.GetValue('Path', $null, 'DoNotExpandEnvironmentNames'); Kind = $k.GetValueKind('Path') }
        }

        # Only processes whose image is inside the scratch directory (exact path prefix), never by name alone.
        function Stop-Scratch {
            Get-Process -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -and $_.Path.StartsWith($ctx.Scratch, [StringComparison]::OrdinalIgnoreCase) } catch { $false } } |
                ForEach-Object { try { $_.Kill(); $_.WaitForExit(5000) | Out-Null } catch {} }
        }

        function Start-Stub([string]$Exe) {
            $p = Start-Process -FilePath $Exe -ArgumentList '--wait' -PassThru -WindowStyle Hidden
            Start-Sleep -Milliseconds 300
            $p
        }

        # ---- update -------------------------------------------------------------------------------------------------
        # The version and the running app of the install in $Dir (default: the sandbox's).
        function Get-Version([string]$Dir = $ctx.Sb.Install) { (Get-Content (Join-Path $Dir 'VERSION.txt') -Raw).Trim() }
        function Get-App([string]$Dir = $ctx.Sb.Install) {
            $exe = Join-Path $Dir 'zookeepr-app.exe'
            @(Get-Process -Name zookeepr-app -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -eq $exe } catch { $false } })
        }

        # $Release as the app downloads it for an update, under version 0.0.2.
        function New-Update([string]$Name, $Release) {
            $dir = Join-Path $ctx.Sb.Root $Name
            New-Item -ItemType Directory $dir | Out-Null
            New-Item -ItemType File (Join-Path $dir '.zookeepr-update') | Out-Null
            $zip = 'zookeepr-0.0.2-windows-x86_64.zip'
            Copy-Item $Release.Zip (Join-Path $dir $zip)
            (Get-Content $Release.Sums -Raw).Replace('0.0.1', '0.0.2') | Set-Content (Join-Path $dir 'SHA256SUMS') -Encoding ASCII
            $dir
        }

        # Runs the update of $Dir while the app runs. When `ready` appears, $Lock (a file) is opened as soon as it is
        # there, so that its folder cannot be renamed, and the app ends.
        function Invoke-AppUpdate([string]$Dir, [string]$Lock) {
            $running = Start-Stub (Join-Path $ctx.Sb.Install 'zookeepr-app.exe')
            $held = New-Object Collections.ArrayList
            $quit = [PowerShell]::Create().AddScript({ param($ready, $id, $lock, $held)
                while (-not (Test-Path -LiteralPath $ready)) { Start-Sleep -Milliseconds 50 }
                if ($lock -and (Test-Path -LiteralPath $lock)) { [void]$held.Add([IO.File]::Open($lock, 'Open', 'Read', 'Read')) }
                Stop-Process -Id $id -Force
                while ($lock -and $held.Count -eq 0) {
                    try { [void]$held.Add([IO.File]::Open($lock, 'Open', 'Read', 'Read')) } catch { Start-Sleep -Milliseconds 20 }
                }
            }).AddArgument((Join-Path $Dir 'ready')).AddArgument($running.Id).AddArgument($Lock).AddArgument($held)
            $null = $quit.BeginInvoke()
            try {
                $r = Invoke-Installer @('-Update', $Dir, '-InstallDir', $ctx.Sb.Install) -Override @{ ZOOKEEPR_HOME = (Join-Path $ctx.Sb.Root 'own-home') }
            } finally { $quit.Stop(); foreach ($file in $held) { $file.Dispose() } }
            @{ Out = $r.Out; Old = $running.Id }
        }

        # Runs $Body once per shell, in its own sandbox.
        function Invoke-InShells([string]$Name, [scriptblock]$Body) {
            foreach ($sh in $ctx.Shells) {
                $ctx.Shell = $sh
                [void](New-Sandbox ($Name + '-' + $sh.Replace('.exe', '')))
                try { & $Body } catch { throw "[$sh] $($_.Exception.Message)`n$($_.ScriptStackTrace)" } finally { Stop-Scratch }
            }
        }
    }

    AfterAll {
        Stop-Scratch
        Remove-Item -LiteralPath $ctx.RegBase -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $ctx.Scratch -Recurse -Force -ErrorAction SilentlyContinue
    }

    # AC-PKG-07
    It 'rejects_checksum_mismatch' {
        Invoke-InShells 'checksum' {
            $sb = $ctx.Sb
            $r1 = New-Release (Join-Path $sb.Root 'rel1') 'v1'
            Tamper $r1.Zip
            $excl = @('\out.txt', '\err.txt', '\rel1')
            $before = Get-Snapshot $sb.Root $excl
            $r = Invoke-Installer @('-Archive', $r1.Zip, '-NoLaunch')
            Assert-True ($r.Code -ne 0) 'exit code is 0 for a tampered zip'
            Assert-True ($r.Out -match 'SHA256') "message names no SHA256: $($r.Out)"
            Assert-True (-not (Test-Path $sb.Install)) 'install dir exists'
            Assert-True (-not (Test-Path $sb.Lnk)) 'shortcut exists'
            Assert-True (Test-SameSnapshot $before (Get-Snapshot $sb.Root $excl)) 'files changed under the sandbox'
            # An upgrade with a tampered zip leaves the installed version as it was.
            $r2 = New-Release (Join-Path $sb.Root 'rel2') 'v2'
            $i = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch'); Assert-True ($i.Code -eq 0) "install failed: $($i.Out)"
            $snap = Get-Snapshot $sb.Install
            $r3 = New-Release (Join-Path $sb.Root 'rel3') 'v3'; Tamper $r3.Zip
            $r = Invoke-Installer @('-Archive', $r3.Zip, '-NoLaunch')
            Assert-True ($r.Code -ne 0 -and $r.Out -match 'SHA256') 'tampered upgrade accepted'
            Assert-True (Test-SameSnapshot $snap (Get-Snapshot $sb.Install)) 'tampered upgrade changed the install'
            # No entry for the zip, or no SHA256SUMS at all, also refuse.
            Set-Content $r2.Sums '' -Encoding ASCII
            $r = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch'); Assert-True ($r.Code -ne 0) 'accepted a zip with no SHA256SUMS entry'
            Remove-Item $r2.Sums
            $r = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch'); Assert-True ($r.Code -ne 0) 'accepted a zip without SHA256SUMS'
            # -Version downloads the zip and SHA256SUMS (a local base directory here); a tampered download is refused.
            $r4 = New-Release (Join-Path $sb.Root 'rel4') 'v4'
            $null = Invoke-Installer @('-Uninstall')
            $r = Invoke-Installer @('-Version', 'v0.0.1', '-BaseUrl', $r4.Dir, '-NoLaunch')
            Assert-True ($r.Code -eq 0 -and (Test-Path (Join-Path $sb.Install 'zookeepr-app.exe'))) "-Version install: $($r.Out)"
            $null = Invoke-Installer @('-Uninstall')
            Tamper $r4.Zip
            $r = Invoke-Installer @('-Version', '0.0.1', '-BaseUrl', $r4.Dir, '-NoLaunch')
            Assert-True ($r.Code -ne 0 -and $r.Out -match 'SHA256' -and -not (Test-Path $sb.Install)) 'a tampered download was installed'
        }
    }

    # AC-PKG-31: what "Update now" runs. The app is a stub that a helper ends once the installer says `ready`.
    It 'update_waits_for_the_app_and_starts_it_again' {
        Invoke-InShells 'update' {
            $sb = $ctx.Sb
            $menu = Join-Path $sb.Root 'Menu'
            $r1 = New-Release (Join-Path $sb.Root 'rel1') 'v1'
            $i = Invoke-Installer @('-Archive', $r1.Zip, '-NoLaunch', '-StartMenuDir', $menu, '-NoPath'); Assert-True ($i.Code -eq 0) "install failed: $($i.Out)"
            $seed = Get-RegPath
            # An update keeps -NoPath.
            $u = Invoke-AppUpdate (New-Update 'up1' $r1)
            Assert-True ((Get-RegPath).Value -ceq $seed.Value) "the update put it on PATH: $($u.Out)"
            Stop-Scratch
            # An install by 0.1.0-alpha.7 says nothing about it: the update adds the entry.
            $file = Join-Path $sb.Install 'install-options.json'
            $options = Get-Content $file -Raw | ConvertFrom-Json
            $options.PSObject.Properties.Remove('NoPath')
            Set-Content $file ($options | ConvertTo-Json) -Encoding UTF8
            $dir = New-Update 'up2' (New-Release (Join-Path $sb.Root 'rel2') 'v2')
            Remove-Item $sb.Log -ErrorAction SilentlyContinue
            $u = Invoke-AppUpdate $dir
            Assert-True ((Get-Version) -eq 'v2') "not updated: $($u.Out)"
            Assert-True (-not (Test-Path (Join-Path $dir 'error.txt'))) "an error was reported: $($u.Out)"
            Assert-True ((Get-RegPath).Value -ceq "$($seed.Value);$($sb.Install)") "PATH after the update: $((Get-RegPath).Value)"
            Assert-True (-not (Test-Path "$($sb.Install).old") -and -not (Test-Path "$($sb.Install).new")) 'a staging or backup dir was left'
            Assert-True ((Get-ItemProperty -LiteralPath $sb.Uninstall).DisplayVersion -ceq '0.0.2') 'the Installed apps entry names the old version'
            $now = Get-App
            Assert-True ($now.Count -eq 1 -and $now[0].Id -ne $u.Old) 'the app was not started again'
            # The same instance, and the shortcut where the install put it.
            Assert-True ((Get-Content $sb.Log -Raw) -match 'zookeepr-app\.exe  ZOOKEEPR_HOME=.*own-home') "started as another instance: $(Get-Content $sb.Log -Raw)"
            Assert-True ((Test-Path (Join-Path $menu 'zookeepr.lnk')) -and -not (Test-Path $sb.Lnk)) 'the shortcut moved'
            Stop-Scratch
            # A damaged zip and programs that do not run here are refused while the app still runs: it is neither told
            # to quit nor started twice.
            $damaged = New-Release (Join-Path $sb.Root 'rel3') 'v3'; Tamper $damaged.Zip
            $refused = @(
                @('damaged', $damaged, 'SHA256'),
                @('no-app', (New-Release (Join-Path $sb.Root 'rel4') 'v3' 'zookeepr-app.exe.broken'), 'does not run on this system: zookeepr-app\.exe: libnew\.dll not found'),
                @('no-cli', (New-Release (Join-Path $sb.Root 'rel5') 'v3' 'zookeepr.exe.broken'), 'does not run on this system: zookeepr\.exe: libnew\.dll not found'))
            foreach ($case in $refused) {
                $dir = New-Update $case[0] $case[1]
                $u = Invoke-AppUpdate $dir
                Assert-True (-not (Test-Path (Join-Path $dir 'ready'))) "$($case[0]): the app was told to quit"
                Assert-True ((Get-Content (Join-Path $dir 'error.txt') -Raw) -match $case[2]) "$($case[0]): the reason was not reported: $($u.Out)"
                Assert-True ((Get-Version) -eq 'v2') "$($case[0]): installed"
                Assert-True (@(Get-App | ForEach-Object Id) -join ',' -eq "$($u.Old)") "$($case[0]): the running app was touched"
                Stop-Scratch
            }
            # Nor is an app started that the user quit in the meantime.
            $null = Invoke-Installer @('-Update', (New-Update 'quit' $damaged), '-InstallDir', $sb.Install)
            Assert-True ((Get-App).Count -eq 0) 'an app nobody told to quit was started'
            # A folder install.ps1 did not make is not updated.
            Remove-Item (Join-Path $sb.Install 'install-options.json')
            $dir = New-Update 'foreign' $r1
            Remove-Item (Join-Path $dir '.zookeepr-update')
            $r = Invoke-Installer @('-Update', $dir, '-InstallDir', $sb.Install)
            Assert-True ($r.Code -ne 0 -and (Get-Version) -eq 'v2') "updated a folder of someone else: $($r.Out)"
            Assert-True ((Get-Content (Join-Path $dir 'error.txt') -Raw) -match 'not installed by') 'the reason was not reported'
            # Nor does the app take the folder for its own, which it would empty.
            Assert-True (-not (Test-Path (Join-Path $dir '.zookeepr-update'))) 'a folder of the user was marked'
        }
    }

    # AC-PKG-31: after `ready` the app is gone. Whatever fails then, the old version is whole, runs again and is told why.
    It 'update_that_fails_after_the_quit_brings_the_old_version_back' {
        Invoke-InShells 'failed' {
            $sb = $ctx.Sb
            $r1 = New-Release (Join-Path $sb.Root 'rel1') 'v1'
            $i = Invoke-Installer @('-Archive', $r1.Zip, '-NoLaunch'); Assert-True ($i.Code -eq 0) "install failed: $($i.Out)"
            $good = New-Release (Join-Path $sb.Root 'rel2') 'v2'
            $crash = New-Release (Join-Path $sb.Root 'rel3') 'v3' 'zookeepr-app.exe.crash'
            $before = Get-Snapshot $sb.Install
            function Assert-OldAgain([string]$What, $Update, [string]$Reason) {
                Assert-True (Test-SameSnapshot $before (Get-Snapshot $sb.Install)) "$What`: the old version is not whole: $($Update.Out)"
                Assert-True (-not (Test-Path "$($sb.Install).old") -and -not (Test-Path "$($sb.Install).new")) "$What`: a staging or backup dir was left"
                $now = Get-App
                Assert-True ($now.Count -eq 1 -and $now[0].Id -ne $Update.Old) "$What`: the old version was not started again: $($Update.Out)"
                Assert-True ((Get-ItemProperty -LiteralPath $sb.Uninstall).DisplayVersion -ceq '0.0.1') "$What`: the Installed apps entry names the new version"
                Assert-True ($Reason -and $Update.Out -match $Reason) "$What`: no reason given: $($Update.Out)"
                Stop-Scratch
            }
            function Get-Reason([string]$Dir) { Get-Content (Join-Path $Dir 'error.txt') -Raw }

            # The installed version cannot be renamed aside, or the new one not into its place.
            $dir = New-Update 'aside' $good
            $u = Invoke-AppUpdate $dir -Lock (Join-Path $sb.Install 'LICENSE')
            Assert-True ((Get-Reason $dir) -match 'cannot replace') "aside: $($u.Out)"
            Assert-OldAgain 'aside' $u 'cannot replace'
            $dir = New-Update 'into' $good
            $u = Invoke-AppUpdate $dir -Lock "$($sb.Install).new\LICENSE"
            Remove-Item -LiteralPath "$($sb.Install).new" -Recurse          # the handle kept the installer from doing it
            Assert-True ((Get-Reason $dir) -match 'zookeepr\.new') "into: $($u.Out)"
            Assert-OldAgain 'into' $u 'zookeepr\.new'

            # The shortcut cannot be written: a folder has its name.
            Remove-Item $sb.Lnk; New-Item -ItemType Directory $sb.Lnk | Out-Null
            $dir = New-Update 'shortcut' $good
            $u = Invoke-AppUpdate $dir
            Assert-OldAgain 'shortcut' $u ([regex]::Escape((Get-Reason $dir)))
            Remove-Item $sb.Lnk

            # The Installed apps entry cannot be written.
            $sub = $sb.Uninstall.Substring('HKCU:\'.Length)
            $me = [Security.Principal.WindowsIdentity]::GetCurrent().User
            $deny = New-Object Security.AccessControl.RegistryAccessRule $me, 'SetValue', 'Deny'
            function Edit-EntryAccess([string]$How) {
                $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($sub, 'ReadWriteSubTree', 'ReadPermissions, ChangePermissions')
                try { $acl = $key.GetAccessControl('Access'); $acl.$How($deny); $key.SetAccessControl($acl) } finally { $key.Dispose() }
            }
            Edit-EntryAccess 'AddAccessRule'
            try { $dir = New-Update 'entry' $good; $u = Invoke-AppUpdate $dir } finally { Edit-EntryAccess 'RemoveAccessRuleSpecific' }
            Assert-OldAgain 'entry' $u ([regex]::Escape((Get-Reason $dir)))

            # The new app ends right after its start; then also with a report that cannot be written.
            $dir = New-Update 'crash' $crash
            $u = Invoke-AppUpdate $dir
            Assert-True (Test-Path (Join-Path $dir '.zookeepr-update')) 'crash: the app would not know the report as its own'
            Assert-True ((Get-Reason $dir) -match 'ended right after its start \(exit code 0x00000003\)') "crash: $($u.Out)"
            Assert-OldAgain 'crash' $u 'ended right after its start'
            $dir = New-Update 'report' $crash
            New-Item -ItemType Directory (Join-Path $dir 'error.txt') | Out-Null
            $u = Invoke-AppUpdate $dir
            Assert-OldAgain 'report' $u 'ended right after its start'

            # Something keeps running from the install dir after the app has quit (30 s, so once).
            if ($ctx.Shell -eq 'powershell.exe') {
                $bridge = Start-Stub (Join-Path $sb.Install 'zookeepr.exe')
                $dir = New-Update 'running' $good
                $u = Invoke-AppUpdate $dir
                Assert-True (-not $bridge.HasExited -and (Get-Reason $dir) -match 'zookeepr\.exe is running') "running: $($u.Out)"
                Assert-OldAgain 'running' $u 'zookeepr\.exe is running'
            }

            # The new version, which crashed, cannot be moved out of the way: the old one runs from where it is.
            $dir = New-Update 'stuck' $crash
            $u = Invoke-AppUpdate $dir -Lock (Join-Path $sb.Install 'zookeepr-app.exe.crash')
            $old = "$($sb.Install).old"
            Assert-True ((Get-Version $old) -eq 'v1' -and (Get-App $old).Count -eq 1) "stuck: the old version does not run: $($u.Out)"
            Assert-True ((Get-Reason $dir) -match 'ended right after its start.*could not be put back and is in .*zookeepr\.old') "stuck: $(Get-Reason $dir)"
        }
    }

    # AC-PKG-08
    It 'per_user_layout_only' {
        Invoke-InShells 'layout' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            # \Local\Microsoft: Windows' own per-profile caches, which appear when a shell starts with a new LOCALAPPDATA.
            $excl = @('\out.txt', '\err.txt', '\rel', '\stub.log', '\Local\Microsoft')
            $before = Get-Snapshot $sb.Root $excl
            $envBefore = Get-RegPath
            $r = Invoke-Installer @('-Archive', $rel.Zip)          # launches the stub app
            Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
            # Exactly the zip's files and the install's options, and nothing else was written outside the install dir and the shortcut.
            $want = @(@(Get-ChildItem $rel.Tree -Recurse -File | ForEach-Object { $_.FullName.Substring($rel.Tree.Length) }) + '\install-options.json' | Sort-Object)
            $got = @(Get-ChildItem $sb.Install -Recurse -File | ForEach-Object { $_.FullName.Substring($sb.Install.Length) } | Sort-Object)
            Assert-True (-not (Compare-Object $want $got)) 'installed files differ from the zip'
            $after = Get-Snapshot $sb.Root ($excl + @('\Local\Programs', '\Roaming\Microsoft'))
            Assert-True (Test-SameSnapshot $before $after) "files outside the install dir changed: $((Compare-Object $before $after | Out-String))"
            $localKids = @(Get-ChildItem (Join-Path $sb.Root 'Local') -Force | Where-Object Name -ne 'Microsoft' | ForEach-Object Name)
            Assert-True (($localKids -join ',') -eq 'Programs') "LOCALAPPDATA holds $($localKids -join ',')"
            Assert-True (@(Get-ChildItem (Join-Path $sb.Root 'Temp') -Force).Count -eq 0) 'temp files left behind'
            Assert-True (Test-Path $sb.Lnk) 'no Start-menu shortcut'
            $envAfter = Get-RegPath
            Assert-True ($envAfter.Value -ceq "$($envBefore.Value);$($sb.Install)" -and $envAfter.Kind -eq $envBefore.Kind) "PATH: $($envAfter.Value)"
            # It launched zookeepr-app.exe from the install dir.
            $deadline = (Get-Date).AddSeconds(10)
            while (-not (Test-Path $sb.Log) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
            Assert-True ((Test-Path $sb.Log) -and (Get-Content $sb.Log -Raw) -match 'zookeepr-app.exe') 'the app was not launched'
            $app = Join-Path $sb.Install 'zookeepr-app.exe'
            Assert-True (@(Get-Process -Name zookeepr-app -ErrorAction SilentlyContinue | Where-Object { try { $_.Path -eq $app } catch { $false } }).Count -eq 1) 'no app process from the install dir'
            Stop-Scratch
            # -NoLaunch launches nothing.
            Remove-Item $sb.Log -ErrorAction SilentlyContinue
            $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "reinstall failed: $($r.Out)"
            Start-Sleep -Milliseconds 500
            Assert-True (-not (Test-Path $sb.Log)) '-NoLaunch started the app'
            # An administrator's PowerShell does not start the app, and says how to.
            $me = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
            $admin = $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
            $r = Invoke-Installer @('-Archive', $rel.Zip) -Override @{ ZOOKEEPR_ALLOW_ELEVATED = $null }
            Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
            Assert-True (($r.Out -match 'from the Start menu') -eq $admin) "elevated is ${admin}: $($r.Out)"
            Assert-True (($r.Out -match 'started zookeepr-app.exe') -ne $admin) "elevated is ${admin}: $($r.Out)"
            Stop-Scratch
            # An upgrade replaces the tree: a file the new release dropped goes, no staging or backup dir is left.
            $r1 = New-Release (Join-Path $sb.Root 'up1') 'v1' 'stale.txt'
            $r2 = New-Release (Join-Path $sb.Root 'up2') 'v2'
            foreach ($x in $r1, $r2) { $i = Invoke-Installer @('-Archive', $x.Zip, '-NoLaunch'); Assert-True ($i.Code -eq 0) "install failed: $($i.Out)" }
            Assert-True ((Get-Content (Join-Path $sb.Install 'VERSION.txt') -Raw).Trim() -eq 'v2') 'not upgraded'
            Assert-True (-not (Test-Path (Join-Path $sb.Install 'stale.txt'))) 'a file the new release dropped is still there'
            Assert-True (-not (Test-Path "$($sb.Install).old") -and -not (Test-Path "$($sb.Install).new")) 'a staging or backup dir was left'
        }
    }

    # AC-PKG-09
    It 'start_menu_shortcut_aumid' {
        Invoke-InShells 'shortcut' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
            Assert-True (Test-Path $sb.Lnk) 'no shortcut'
            # Read it back in a fresh process: the shell link's target, icon, directory and AppUserModel.ID.
            $probe = Join-Path $sb.Root 'probe.ps1'
            @"
param([string]`$RegistryRoot, [string]`$Wsl)
# The installer's shell-link type, without running the installer.
Add-Type -TypeDefinition ([regex]::Match((Get-Content -Raw '$($ctx.Installer)'), "(?s)@'\r?\n(.*?)\r?\n'@").Groups[1].Value)
`$sh = New-Object -ComObject WScript.Shell
`$l = `$sh.CreateShortcut('$($sb.Lnk)')
"target=`$(`$l.TargetPath)"
"icon=`$(`$l.IconLocation)"
"dir=`$(`$l.WorkingDirectory)"
"aumid=`$([Zookeepr.Install.Native]::ReadAumid('$($sb.Lnk)'))"
"@ | Set-Content $probe -Encoding ASCII
            $p = Invoke-Installer @() $probe
            $facts = @{}
            foreach ($line in ($p.Out -split "`r?`n")) { if ($line -match '^(target|icon|dir|aumid)=(.*)$') { $facts[$Matches[1]] = $Matches[2] } }
            Assert-True ($facts['target'] -ieq (Join-Path $sb.Install 'zookeepr-app.exe')) "target is $($facts['target'])"
            Assert-True ($facts['icon'] -ieq ((Join-Path $sb.Install 'icons\zookeepr.ico') + ',0')) "icon is $($facts['icon'])"
            Assert-True ($facts['dir'] -ieq $sb.Install) "working dir is $($facts['dir'])"
            Assert-True ($facts['aumid'] -ceq 'zookeepr.app') "AUMID is '$($facts['aumid'])'"
            # The id equals the constant the app raises its toasts under.
            $src = Get-Content (Join-Path $ctx.Root 'crates\zookeepr-app\src\vm\attention.rs') -Raw
            Assert-True ($src -match 'pub const AUMID: &str = "zookeepr\.app";') 'the app AUMID constant is not zookeepr.app'
        }
        if ($env:ZK_INSTALL_TEST_REAL_START_MENU -eq '1') {
            # Get-StartApps reads the real Start menu: the shortcut goes there (install dir stays in the scratch
            # sandbox) and is removed again. Get-StartApps is a Windows PowerShell cmdlet (it is not in pwsh 7), and
            # the shell's index may lag the new file.
            $ctx.Shell = 'powershell.exe'
            $sb = New-Sandbox 'startapps'
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $realMenu = Join-Path ([Environment]::GetFolderPath('StartMenu')) 'Programs'
            $lnk = Join-Path $realMenu 'zookeepr.lnk'
            Assert-True (-not (Test-Path $lnk)) "a real $lnk exists already; not touching it"
            $inst = $sb.Install
            try {
                $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch', '-InstallDir', $inst, '-StartMenuDir', $realMenu)
                Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
                $app = $null
                for ($i = 0; $i -lt 40 -and -not $app; $i++) {
                    $app = & powershell.exe -NoLogo -NoProfile -Command "Get-StartApps zookeepr | Where-Object Name -eq 'zookeepr' | ForEach-Object { `$_.AppID }" | Select-Object -First 1
                    if (-not $app) { Start-Sleep -Milliseconds 500 }
                }
                Assert-True ($app -ceq 'zookeepr.app') "Get-StartApps AppID is '$app'"
            } finally {
                $r = Invoke-Installer @('-Uninstall', '-InstallDir', $inst, '-StartMenuDir', $realMenu)
                Assert-True (-not (Test-Path $lnk)) 'real shortcut left behind'
            }
        }
    }

    # AC-PKG-11
    It 'refuses_while_app_running_tolerates_core' {
        Invoke-InShells 'running' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
            # A native core runs from its own versioned directory.
            $coreDir = Join-Path $sb.LocalData 'core\0.0.1-abcd1234'
            New-Item -ItemType Directory $coreDir -Force | Out-Null
            Copy-Item $ctx.Stub (Join-Path $coreDir 'zookeepr.exe')
            $core = Start-Stub (Join-Path $coreDir 'zookeepr.exe')
            $app = Start-Stub (Join-Path $sb.Install 'zookeepr-app.exe')
            try {
                $snap = Get-Snapshot $sb.Install
                $r2 = New-Release (Join-Path $sb.Root 'rel2') 'v2'
                $r = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch')
                Assert-True ($r.Code -ne 0) 'installed over a running app'
                Assert-True ($r.Out -match 'zookeepr-app\.exe is running') "message does not name the app: $($r.Out)"
                Assert-True (Test-SameSnapshot $snap (Get-Snapshot $sb.Install)) 'a refused install changed files'
                $app.Kill(); $app.WaitForExit(5000) | Out-Null
                $r = Invoke-Installer @('-Archive', $r2.Zip, '-NoLaunch')
                Assert-True ($r.Code -eq 0) "install with only a core running failed: $($r.Out)"
                Assert-True ((Get-Content (Join-Path $sb.Install 'VERSION.txt') -Raw).Trim() -eq 'v2') 'not upgraded'
                Assert-True (-not $core.HasExited) 'the core was stopped'
                # An uninstall stops the running app (it asks first only when someone can answer); the core process is
                # left to `zookeepr core stop`.
                $app = Start-Stub (Join-Path $sb.Install 'zookeepr-app.exe')
                $r = Invoke-Installer @('-Uninstall')
                Assert-True ($r.Code -eq 0 -and $r.Out -match 'stopped zookeepr') "uninstall with the app running: $($r.Out)"
                Assert-True ($app.WaitForExit(5000)) 'the app still runs'
                Assert-True (-not (Test-Path $sb.Install)) 'install dir left'
                Assert-True (-not $core.HasExited) 'the core process was killed'
            } finally { foreach ($p in $core, $app) { try { if (-not $p.HasExited) { $p.Kill() } } catch {} } }
        }
    }

    # AC-PKG-12
    It 'path_gets_one_entry_or_none' {
        Invoke-InShells 'path' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $seed = Get-RegPath
            # -AddToPath is what asked for it before 0.1.0-alpha.8.
            foreach ($more in @(), @('-AddToPath')) {
                $r = Invoke-Installer (@('-Archive', $rel.Zip, '-NoLaunch') + $more); Assert-True ($r.Code -eq 0) "install $more failed: $($r.Out)"
            }
            $now = Get-RegPath
            $entries = @($now.Value -split ';')
            Assert-True (@($entries | Where-Object { $_ -ieq $sb.Install }).Count -eq 1) "install dir is not on PATH exactly once: $($now.Value)"
            Assert-True ($entries[0] -eq 'C:\zk-a' -and $entries[1] -eq '%USERPROFILE%\zk-bin' -and $entries[2] -eq 'C:\zk-b') "other entries disturbed: $($now.Value)"
            Assert-True ($now.Kind -eq 'ExpandString') "PATH kind became $($now.Kind)"
            $r = Invoke-Installer @('-Uninstall'); Assert-True ($r.Code -eq 0) "uninstall failed: $($r.Out)"
            $now = Get-RegPath
            Assert-True ($now.Value -ceq $seed.Value -and $now.Kind -eq $seed.Kind) "uninstall did not restore PATH: $($now.Value)"
            # -NoPath leaves it out, and takes off again what an install before added.
            foreach ($more in @('-NoPath'), @(), @('-NoPath')) {
                $r = Invoke-Installer (@('-Archive', $rel.Zip, '-NoLaunch') + $more); Assert-True ($r.Code -eq 0) "install $more failed: $($r.Out)"
                $now = Get-RegPath
                $on = @($now.Value -split ';' | Where-Object { $_ -ieq $sb.Install }).Count -eq 1
                Assert-True ($on -eq (-not $more)) "after install ${more}: $($now.Value)"
            }
            Assert-True ($now.Value -ceq $seed.Value -and $now.Kind -eq $seed.Kind) "-NoPath did not restore PATH: $($now.Value)"
            # The folder is found by another spelling, which stays; and a PATH longer than setx could write stays whole.
            $long = "%LOCALAPPDATA%\Programs\zookeepr\;C:\zk-" + ('x' * 3000) + ';'
            Set-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name Path -Value $long -Type ExpandString
            $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
            Assert-True ((Get-RegPath).Value -ceq $long) "another spelling: $((Get-RegPath).Value)"
            $long = 'C:\zk-' + ('x' * 3000) + ';'
            Set-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name Path -Value $long -Type ExpandString
            $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
            Assert-True ((Get-RegPath).Value -ceq ($long + $sb.Install)) "a long PATH: $((Get-RegPath).Value)"
        }
    }

    # AC-PKG-25 (Windows)
    It 'default_install_is_a_command' {
        Invoke-InShells 'command' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
            # A new cmd takes the user PATH from this registry value.
            $userPath = [Environment]::ExpandEnvironmentVariables((Get-RegPath).Value)
            $found = & cmd.exe /d /c "set PATH=$userPath&& %SystemRoot%\System32\where.exe zookeepr 2>nul"
            Assert-True ($found -ieq (Join-Path $sb.Install 'zookeepr.exe')) "where.exe found: $found"
        }
    }

    # AC-PKG-13
    It 'uninstall_keeps_data_unless_purge' {
        Invoke-InShells 'uninstall' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $runKey = "$($sb.Reg)\Software\Microsoft\Windows\CurrentVersion\Run"
            $aumidKey = "$($sb.Reg)\Software\Classes\AppUserModelId\zookeepr.app"
            $seedPath = Get-RegPath
            function Prepare {
                $i = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($i.Code -eq 0) "install failed: $($i.Out)"
                New-Item -ItemType Directory (Join-Path $sb.Data 'x') -Force | Out-Null
                Set-Content (Join-Path $sb.Data 'config.toml') 'a=1' -Encoding ASCII
                New-Item -ItemType Directory (Join-Path $sb.LocalData 'core\0.0.1-abcd1234') -Force | Out-Null
                Set-Content (Join-Path $sb.LocalData 'workspace.json') '{}' -Encoding ASCII
                Set-ItemProperty -LiteralPath $runKey -Name zookeepr -Value ('"' + (Join-Path $sb.Install 'zookeepr-app.exe') + '" --background')
                New-Item $aumidKey -Force | Out-Null
                Set-ItemProperty -LiteralPath $aumidKey -Name IconUri -Value (Join-Path $sb.Install 'icons\zookeepr-toast.png')
            }
            New-WslStub
            Prepare
            Remove-Item $sb.Log -ErrorAction SilentlyContinue
            # Windows holds a program that has just ended a moment longer: until half a second after its last run here.
            $hold = [PowerShell]::Create().AddScript({ param($exe, $log)
                $file = [IO.File]::Open($exe, 'Open', 'Read', 'Read')
                try {
                    $deadline = [DateTime]::UtcNow.AddSeconds(60)
                    while ([DateTime]::UtcNow -lt $deadline -and -not ((Test-Path -LiteralPath $log) -and
                            (Select-String -LiteralPath $log -SimpleMatch '-d Debian' -Quiet))) { Start-Sleep -Milliseconds 20 }
                    Start-Sleep -Milliseconds 500
                } finally { $file.Dispose() }
            }).AddArgument((Join-Path $sb.Install 'zookeepr.exe')).AddArgument($sb.Log)
            $holding = $hold.BeginInvoke()
            $r = Invoke-Installer @('-Uninstall'); Assert-True ($r.Code -eq 0) "uninstall failed: $($r.Out)"
            $null = $hold.EndInvoke($holding); $hold.Dispose()
            # Cores, PTY holders and session hooks: natively, then in each distro (the script carries the hook removal);
            # nothing is purged without -Purge.
            $log = @(Get-Content $sb.Log)
            $want = @('zookeepr.exe core stop --no-resume', 'zookeepr.exe agent hooks remove',
                      'wsl.exe -d Ubuntu --exec /bin/sh -s stop .local/share/zookeepr 0 +script',
                      'wsl.exe -d Debian --exec /bin/sh -s stop .local/share/zookeepr 0 +script')
            Assert-True (-not (Compare-Object $want $log -SyncWindow 0)) "uninstall ran: $($log -join ' | ')"
            Assert-True (-not (Test-Path $sb.Install)) 'install dir left'
            Assert-True (-not (Test-Path $sb.Lnk)) 'shortcut left'
            Assert-True (-not (Test-Path $sb.Uninstall)) 'Installed apps entry left'
            Assert-True (-not (Get-ItemProperty -LiteralPath $runKey -Name zookeepr -ErrorAction SilentlyContinue)) 'Run value left'
            Assert-True (-not (Test-Path $aumidKey)) 'toast registration left'
            $now = Get-RegPath; Assert-True ($now.Value -ceq $seedPath.Value) "PATH not restored: $($now.Value)"
            Assert-True ((Test-Path (Join-Path $sb.Data 'config.toml')) -and (Test-Path (Join-Path $sb.LocalData 'workspace.json')) -and (Test-Path (Join-Path $sb.LocalData 'core\0.0.1-abcd1234'))) 'uninstall removed data'
            # A Run value that starts something else is not ours to delete.
            Set-ItemProperty -LiteralPath $runKey -Name zookeepr -Value 'C:\elsewhere\zookeepr-app.exe --background'
            $r = Invoke-Installer @('-Uninstall'); Assert-True ($r.Code -eq 0) "second uninstall failed: $($r.Out)"
            Assert-True ([bool](Get-ItemProperty -LiteralPath $runKey -Name zookeepr -ErrorAction SilentlyContinue)) 'a foreign Run value was removed'
            Remove-ItemProperty -LiteralPath $runKey -Name zookeepr
            # -Purge: stops the core first, then removes the data too, and the state in the distro that had a core. Run
            # in a terminal of another zookeepr instance (a dev build's: its home, state dir and socket), every step
            # targets the installed instance, never the terminal's (dogfooding, AC-PKG-29).
            $dev = Join-Path $sb.Root 'dev'
            foreach ($d in 'home', 'state') { New-Item -ItemType Directory (Join-Path $dev $d) -Force | Out-Null; Set-Content (Join-Path $dev "$d\keep") 'x' }
            $terminal = @{ ZOOKEEPR_HOME = (Join-Path $dev 'home'); ZOOKEEPR_STATE_DIR = (Join-Path $dev 'state')
                ZOOKEEPR_SOCKET = (Join-Path $dev 'home\run\core.sock'); ZOOKEEPR_TERMINAL_ID = 't_1'; ZOOKEEPR_ENV = 'native'
                ZOOKEEPR_BIN_DIR = (Join-Path $dev 'state\terminal-bin') }
            Prepare
            Remove-Item $sb.Log -ErrorAction SilentlyContinue
            $r = Invoke-Installer @('-Uninstall', '-Purge') -Override ($terminal + @{ ZK_STUB_STUCK = '1' })
            $said = $r.Out -replace '\s+', ' '
            Assert-True ($said -like '*the next start may bring terminals back*' -and $said -like '*no zookeepr core was running*') "nothing about the terminals: $said"
            Assert-True ($r.Code -eq 0) "purge failed: $($r.Out)"
            $log = @(Get-Content $sb.Log)
            $want = @('zookeepr.exe core stop --no-resume', 'zookeepr.exe agent hooks remove',
                      'wsl.exe -d Ubuntu --exec /bin/sh -s stop .local/share/zookeepr 0 +script',
                      'wsl.exe -d Debian --exec /bin/sh -s stop .local/share/zookeepr 0 +script',
                      'wsl.exe -d Ubuntu --exec /bin/sh -s purge .local/share/zookeepr 0 +script')
            Assert-True (-not (Compare-Object $want $log -SyncWindow 0)) "purge ran: $($log -join ' | ')"
            Assert-True (-not (Test-Path $sb.Data) -and -not (Test-Path $sb.LocalData)) 'purge left data'
            Assert-True ((Test-Path (Join-Path $dev 'home\keep')) -and (Test-Path (Join-Path $dev 'state\keep'))) 'purge deleted the dev instance'
            Assert-True (-not (Test-Path $sb.Install) -and -not (Test-Path $sb.Lnk)) 'purge left the install'
            # An isolated ZOOKEEPR_HOME in the user's environment (what the Start-menu shortcut starts with) is the
            # installed instance: its own WSL root, .zookeepr-home/<FNV-1a 32 of the normalized path> (D52); the app the
            # install starts runs in it too.
            Set-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name ZOOKEEPR_HOME -Value 'C:\zk-test\.\Home\'
            $i = Invoke-Installer @('-Archive', $rel.Zip) -Override $terminal; Assert-True ($i.Code -eq 0) "install failed: $($i.Out)"
            $app = 'zookeepr-app.exe  ZOOKEEPR_HOME=C:\zk-test\Home\'
            for ($n = 0; $n -lt 100 -and -not ((Test-Path $sb.Log) -and @(Get-Content $sb.Log) -contains $app); $n++) { Start-Sleep -Milliseconds 100 }
            Assert-True (@(Get-Content $sb.Log) -contains $app) "the app started as: $(Get-Content $sb.Log -Raw)"
            Remove-Item $sb.Log
            $r = Invoke-Installer @('-Uninstall') -Override ($terminal + @{ ZK_STUB_OLD = '1' }); Assert-True ($r.Code -eq 0) "isolated uninstall failed: $($r.Out)"
            $log = @(Get-Content $sb.Log)
            # An older program is asked again without the flag it does not know.
            $want = @('zookeepr.exe core stop --no-resume ZOOKEEPR_HOME=C:\zk-test\Home\', 'zookeepr.exe core stop ZOOKEEPR_HOME=C:\zk-test\Home\', 'zookeepr.exe agent hooks remove ZOOKEEPR_HOME=C:\zk-test\Home\',
                      'wsl.exe -d Ubuntu --exec /bin/sh -s stop .zookeepr-home/3e8afdb5 1 +script',
                      'wsl.exe -d Debian --exec /bin/sh -s stop .zookeepr-home/3e8afdb5 1 +script')
            Assert-True (-not (Compare-Object $want $log -SyncWindow 0)) "isolated uninstall ran: $($log -join ' | ')"
            # Its purge deletes that home, and leaves the default dirs (another instance's) alone.
            $iso = Join-Path $sb.Root 'iso'
            Set-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name ZOOKEEPR_HOME -Value $iso
            Prepare
            New-Item -ItemType Directory (Join-Path $iso 'state') -Force | Out-Null
            Remove-Item $sb.Log
            $r = Invoke-Installer @('-Uninstall', '-Purge') -Override $terminal; Assert-True ($r.Code -eq 0) "isolated purge failed: $($r.Out)"
            Assert-True (-not (Test-Path $iso)) 'the isolated purge left its home'
            Assert-True ((Test-Path (Join-Path $sb.Data 'config.toml')) -and (Test-Path (Join-Path $sb.LocalData 'workspace.json'))) 'the isolated purge deleted the default data'
            Assert-True ((Test-Path (Join-Path $dev 'home\keep')) -and (Test-Path (Join-Path $dev 'state\keep'))) 'the isolated purge deleted the dev instance'
            Assert-True (@(Get-Content $sb.Log) -match '^wsl\.exe -d Ubuntu --exec /bin/sh -s purge \.zookeepr-home/[0-9a-f]{8} 1 \+script$') "isolated purge in WSL: $(Get-Content $sb.Log -Raw)"
            # A state dir of the installed instance's own (the user's environment) is the one the calls get and -Purge
            # deletes; the terminal's stays.
            $own = Join-Path $sb.Root 'own-state'
            Remove-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name ZOOKEEPR_HOME
            Set-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name ZOOKEEPR_STATE_DIR -Value $own
            Prepare
            New-Item -ItemType Directory $own -Force | Out-Null
            Remove-Item $sb.Log -ErrorAction SilentlyContinue
            $r = Invoke-Installer @('-Uninstall', '-Purge') -Override $terminal; Assert-True ($r.Code -eq 0) "purge with a state dir failed: $($r.Out)"
            $log = @(Get-Content $sb.Log)
            Assert-True ($log -contains "zookeepr.exe core stop --no-resume ZOOKEEPR_STATE_DIR=$own") "core stop ran as: $($log -join ' | ')"
            Assert-True ($log -contains "zookeepr.exe agent hooks remove ZOOKEEPR_STATE_DIR=$own") "hook removal ran as: $($log -join ' | ')"
            Assert-True (-not (Test-Path $own)) 'the purge left the installed state dir'
            Assert-True ((Test-Path (Join-Path $dev 'home\keep')) -and (Test-Path (Join-Path $dev 'state\keep'))) 'the purge deleted the dev instance'
            # A folder of the user's that holds the state, or is given as the install dir, keeps his files (AC-SSH-85).
            $mine = Join-Path $sb.Root 'mine'
            New-Item -ItemType Directory (Join-Path $mine 'core\src') -Force | Out-Null
            Set-Content (Join-Path $mine 'core\src\main.c') 'x'; Set-Content (Join-Path $mine 'notes.txt') 'x'
            Set-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name ZOOKEEPR_STATE_DIR -Value $mine
            Prepare
            Set-Content (Join-Path $mine 'workspace.json') '{}'
            # The state dir is a junction to another drive, with a file of his in it.
            $disk = Join-Path $sb.Root 'disk'
            Move-Item $sb.LocalData $disk; Set-Content (Join-Path $disk 'photo.txt') 'x'
            New-Item -ItemType Junction -Path $sb.LocalData -Value $disk | Out-Null
            $r = Invoke-Installer @('-Uninstall', '-Purge') -Override $terminal; Assert-True ($r.Code -eq 0) "purge of a shared state dir failed: $($r.Out)"
            Assert-True ((Test-Path (Join-Path $mine 'core\src\main.c')) -and (Test-Path (Join-Path $mine 'notes.txt'))) 'the purge took files of the user'
            Assert-True (-not (Test-Path (Join-Path $mine 'workspace.json'))) 'the purge left the state'
            Assert-True ((Test-Path (Join-Path $disk 'photo.txt')) -and -not (Test-Path (Join-Path $disk 'workspace.json')) -and -not (Test-Path $sb.LocalData)) 'the purge of a junction'
            Remove-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name ZOOKEEPR_STATE_DIR
            foreach ($a in @('-Archive', $rel.Zip, '-NoLaunch', '-InstallDir', $mine), @('-Uninstall', '-Purge', '-InstallDir', $mine)) {
                $r = Invoke-Installer $a; Assert-True ($r.Code -ne 0) "a folder of the user was taken as the install dir: $($r.Out)"
                Assert-True (Test-Path (Join-Path $mine 'notes.txt')) "$($a[0]) took files of the user"
            }
            # At the top of a ZOOKEEPR_HOME that is a project of his only what zookeepr puts there goes.
            Set-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name ZOOKEEPR_HOME -Value $mine
            Prepare
            foreach ($f in 'config.toml', 'usage.json', 'hooks\hooks.json', 'envs\dev.json', 'update\ready') {
                New-Item -ItemType Directory (Split-Path (Join-Path $mine $f)) -Force | Out-Null; Set-Content (Join-Path $mine $f) 'x'
            }
            foreach ($d in 'state', 'core\0.0.1-abcd1234', 'files') { New-Item -ItemType Directory (Join-Path $mine $d) -Force | Out-Null }
            Set-Content (Join-Path $mine 'state\workspace.json') '{}'
            $r = Invoke-Installer @('-Uninstall', '-Purge') -Override $terminal; Assert-True ($r.Code -eq 0) "purge of a project as the home failed: $($r.Out)"
            foreach ($f in 'config.toml', 'usage.json', 'hooks\hooks.json', 'envs\dev.json', 'update\ready', 'files', 'core\src\main.c') {
                Assert-True (Test-Path (Join-Path $mine $f)) "the purge took $f of the user"
            }
            Assert-True (-not (Test-Path (Join-Path $mine 'state')) -and -not (Test-Path (Join-Path $mine 'core\0.0.1-abcd1234'))) 'the purge left the instance'
            Remove-ItemProperty -LiteralPath "$($sb.Reg)\Environment" -Name ZOOKEEPR_HOME
            $r = Invoke-Installer @('-Purge'); Assert-True ($r.Code -ne 0) '-Purge without -Uninstall was accepted'
        }
    }

    # Every folder in OneDrive is a reparse point that is no link: what is in it goes with it. A junction's target stays.
    It 'onedrive_folders_are_no_links' {
        $ast = [Management.Automation.Language.Parser]::ParseFile($ctx.Installer, [ref]$null, [ref]$null)
        foreach ($name in 'Test-Link', 'Remove-Tree', 'Same-Dir') {
            . ([scriptblock]::Create($ast.Find({ param($a) $a -is [Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -eq $name }, $true).Extent.Text))
        }
        $reparse = [IO.FileAttributes]'Directory, ReparsePoint'
        Assert-True (-not (Test-Link ([pscustomobject]@{ Attributes = $reparse; LinkType = $null }))) 'a OneDrive folder is taken for a link'
        $dir = Join-Path $ctx.Scratch 'links'; $target = Join-Path $ctx.Scratch 'links-target'
        New-Item -ItemType Directory (Join-Path $dir 'sub') -Force | Out-Null; New-Item -ItemType Directory $target -Force | Out-Null
        Set-Content (Join-Path $dir 'sub\file') 'x'; Set-Content (Join-Path $target 'mine') 'x'
        New-Item -ItemType Junction -Path (Join-Path $dir 'junction') -Value $target | Out-Null
        Assert-True (Test-Link (Get-Item -LiteralPath (Join-Path $dir 'junction') -Force)) 'a junction is no link'
        Remove-Tree $dir
        Assert-True (-not (Test-Path $dir) -and (Test-Path (Join-Path $target 'mine'))) 'the junction was followed'
    }

    # AC-PKG-29: uninstall stops the installed app first; someone who can answer is asked, and a "no" changes nothing.
    It 'uninstall_stops_the_app_asking_first' {
        Invoke-InShells 'stopapp' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $i = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($i.Code -eq 0) "install failed: $($i.Out)"
            $exe = Join-Path $sb.Install 'zookeepr-app.exe'
            New-Item -ItemType Directory $sb.Data -Force | Out-Null
            Set-Content (Join-Path $sb.Data 'config.toml') 'a=1' -Encoding ASCII
            $app = Start-Stub $exe
            $r = Invoke-Installer @('-Uninstall', '-Purge')
            Assert-True ($r.Code -eq 0) "purge with the app running failed: $($r.Out)"
            Assert-True ($app.WaitForExit(5000)) 'the app still runs'
            Assert-True (-not (Test-Path $sb.Install) -and -not (Test-Path $sb.Data)) 'the purge left files'

            # With a console there is a question first. A child's console cannot be answered from here: the script's own
            # functions run with the two console probes replaced.
            $i = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($i.Code -eq 0) "reinstall failed: $($i.Out)"
            $app = Start-Stub $exe
            $ast = [Management.Automation.Language.Parser]::ParseFile($ctx.Installer, [ref]$null, [ref]$null)
            $defs = $ast.FindAll({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and
                    $n.Name -in 'Fail', 'Say', 'Test-Under', 'Get-Running', 'Stop-App' }, $true)
            Assert-True ($defs.Count -eq 5) "found $($defs.Count) of the functions"
            $asked = Join-Path $sb.Root 'asked.txt'
            function Invoke-StopApp([string]$Answer) {
                & {
                    foreach ($d in $defs) { . ([scriptblock]::Create($d.Extent.Text)) }
                    function Test-Interactive { $true }
                    function Ask([string]$Question) { Set-Content -LiteralPath $asked -Value $Question; $Answer -eq 'y' }
                    Stop-App $sb.Install
                }
            }
            $refused = $null
            try { Invoke-StopApp 'n' } catch { $refused = $_.Exception.Message }
            Assert-True ($refused -like '*nothing was uninstalled*') "a no was not refused: $refused"
            Assert-True ((Get-Content $asked) -like "*running*pid $($app.Id)*") "asked: $(Get-Content $asked)"
            Assert-True (-not $app.HasExited) 'the app was stopped against the answer'
            Invoke-StopApp 'y'
            Assert-True ($app.WaitForExit(5000)) 'a yes left the app running'
        }
    }

    # In a terminal of the installed instance the core stop would end the uninstall half done: refused before anything
    # is stopped or removed. The terminal names that instance's socket, or its ZOOKEEPR_BIN_DIR a dir of it.
    It 'uninstall_refused_in_its_own_terminal' {
        Invoke-InShells 'ownterminal' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $i = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($i.Code -eq 0) "install failed: $($i.Out)"
            $own = @(
                @{ ZOOKEEPR_SOCKET = (Join-Path $sb.LocalData 'run\core.sock') },
                @{ ZOOKEEPR_SOCKET = (Join-Path $sb.LocalData 'RUN\.\core.sock') },
                @{ ZOOKEEPR_BIN_DIR = (Join-Path $sb.LocalData 'terminal-bin') },
                @{ ZOOKEEPR_BIN_DIR = (Join-Path $sb.LocalData 'core\0.0.1-abcd1234') })
            $app = Start-Stub (Join-Path $sb.Install 'zookeepr-app.exe')
            Remove-Item $sb.Log -ErrorAction SilentlyContinue
            foreach ($terminal in $own) {
                $terminal.ZOOKEEPR_TERMINAL_ID = 't_1'
                $r = Invoke-Installer @('-Uninstall', '-Purge') -Override $terminal
                $what = $terminal.Values -join ' '
                Assert-True ($r.Code -ne 0 -and $r.Out -like '*nothing was uninstalled*') "not refused in $what`: $($r.Out)"
                Assert-True (-not $app.HasExited -and (Test-Path $sb.Install) -and -not (Test-Path $sb.Log)) "something ran in $what"
            }
        }
    }

    # Where the release comes from (README: the unzipped folder, a zip beside the script, -Version).
    It 'sources_extracted_folder_and_zip_beside_script' {
        Invoke-InShells 'sources' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $name = 'zookeepr-0.0.1-windows-x86_64'
            function New-Unzipped([string]$Dir, [string]$Into, [bool]$WithZip) {
                New-Item -ItemType Directory $Dir -Force | Out-Null
                if ($WithZip) { Copy-Item $rel.Zip $Dir; Copy-Item $rel.Sums $Dir }
                [IO.Compression.ZipFile]::ExtractToDirectory($rel.Zip, $Into)
            }
            # A bare unzipped folder: installs it, saying nothing was verified.
            $bare = Join-Path $sb.Root 'bare'
            New-Unzipped $bare $bare $false
            $r = Invoke-Installer @('-NoLaunch') (Join-Path $bare "$name\install.ps1")
            Assert-True ($r.Code -eq 0 -and $r.Out -match 'without a checksum') "bare-folder install: $($r.Code) $($r.Out)"
            Assert-True (Test-Path (Join-Path $sb.Install 'zookeepr-app.exe')) 'bare folder not installed'
            $null = Invoke-Installer @('-Uninstall')
            # Expand-Archive -DestinationPath <zip's folder>: the folder sits beside the zip and SHA256SUMS, which are
            # verified and installed instead; tampered, they are refused.
            $beside = Join-Path $sb.Root 'beside'
            New-Unzipped $beside $beside $true
            $script = Join-Path $beside "$name\install.ps1"
            $r = Invoke-Installer @('-NoLaunch') $script
            Assert-True ($r.Code -eq 0 -and $r.Out -match 'SHA256 ok') "verified install from beside the folder: $($r.Out)"
            $null = Invoke-Installer @('-Uninstall')
            # Explorer's Extract All: <zip's folder>\<name>\<name>\install.ps1, the zip two levels up.
            $nested = Join-Path $sb.Root 'extractall'
            New-Unzipped $nested (Join-Path $nested $name) $true
            $r = Invoke-Installer @('-NoLaunch') (Join-Path $nested "$name\$name\install.ps1")
            Assert-True ($r.Code -eq 0 -and $r.Out -match 'SHA256 ok') "verified install from the Extract All layout: $($r.Out)"
            $null = Invoke-Installer @('-Uninstall')
            Tamper (Join-Path $beside "$name.zip")
            $r = Invoke-Installer @('-NoLaunch') $script
            Assert-True ($r.Code -ne 0 -and $r.Out -match 'SHA256' -and -not (Test-Path $sb.Install)) 'a tampered zip beside the folder was accepted'
            # A zip beside the script.
            $loose = Join-Path $sb.Root 'loose'
            New-Item -ItemType Directory $loose | Out-Null
            Copy-Item $rel.Zip $loose; Copy-Item $rel.Sums $loose
            $script = (Copy-Item $ctx.Installer (Join-Path $loose 'install.ps1') -PassThru).FullName
            $r = Invoke-Installer @('-NoLaunch') $script
            Assert-True ($r.Code -eq 0 -and $r.Out -match 'SHA256 ok') "zip beside the script: $($r.Out)"
            $null = Invoke-Installer @('-Uninstall')
            # Nothing to install from.
            $empty = Join-Path $sb.Root 'empty'; New-Item -ItemType Directory $empty | Out-Null
            $r = Invoke-Installer @('-NoLaunch') (Copy-Item $ctx.Installer (Join-Path $empty 'install.ps1') -PassThru).FullName
            Assert-True ($r.Code -ne 0) 'installed from nothing'
        }
    }

    # AC-PKG-27
    It 'installed_apps_entry' {
        Invoke-InShells 'entry' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            foreach ($i in 1, 2) {
                $r = Invoke-Installer @('-Archive', $rel.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "install #$i failed: $($r.Out)"
            }
            $k = Get-ItemProperty -LiteralPath $sb.Uninstall
            $copy = Join-Path $sb.Install 'install.ps1'
            $menu = Split-Path -Parent $sb.Lnk
            $shell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
            $cmd = "`"$shell`" -NoProfile -ExecutionPolicy Bypass -File `"$copy`" -Uninstall -InstallDir `"$($sb.Install)`" -StartMenuDir `"$menu`""
            Assert-True ($k.DisplayName -ceq 'zookeepr' -and $k.DisplayVersion -ceq '0.0.1' -and $k.Publisher) "name, version, publisher: $($k.DisplayName) $($k.DisplayVersion) $($k.Publisher)"
            Assert-True ($k.InstallLocation -eq $sb.Install -and $k.DisplayIcon -eq (Join-Path $sb.Install 'icons\zookeepr.ico')) "location $($k.InstallLocation), icon $($k.DisplayIcon)"
            Assert-True ($k.UninstallString -ceq $cmd -and $k.QuietUninstallString -ceq "$cmd -Quiet") "uninstall: $($k.UninstallString) / $($k.QuietUninstallString)"
            Assert-True ($k.NoModify -eq 1 -and $k.NoRepair -eq 1 -and $k.EstimatedSize -ge 1) 'NoModify, NoRepair or EstimatedSize'
            Assert-True (Test-Path $copy -PathType Leaf) 'the entry runs an install.ps1 that is not there'
            # What the entry runs, quietly: the installed copy removes everything, itself and the entry included.
            $r = Invoke-Installer @('-Uninstall', '-Quiet', '-InstallDir', $sb.Install, '-StartMenuDir', $menu) $copy
            Assert-True ($r.Code -eq 0) "quiet uninstall failed: $($r.Out)"
            Assert-True (-not (Test-Path $sb.Install) -and -not (Test-Path $sb.Lnk) -and -not (Test-Path $sb.Uninstall)) 'the quiet uninstall left something'
            Assert-True ($r.Out -match 'kept your data') 'the quiet uninstall purged'
            # A zip of an older release bundles an install.ps1 without -Quiet and without the entry: the entry runs this
            # script instead, which knows both.
            $old = Join-Path $sb.Root 'old-install.ps1'
            Set-Content $old "[CmdletBinding()]`nparam([string]`$InstallDir, [string]`$StartMenuDir, [switch]`$Uninstall)`n'old install.ps1'" -Encoding ASCII
            $older = New-Release (Join-Path $sb.Root 'older') 'v0' -Script $old
            $r = Invoke-Installer @('-Archive', $older.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "older install failed: $($r.Out)"
            Assert-True ((Get-Content -Raw $copy) -ceq (Get-Content -Raw $ctx.Installer)) 'the entry runs the older release''s install.ps1'
            $r = Invoke-Installer @('-Uninstall', '-Quiet', '-InstallDir', $sb.Install, '-StartMenuDir', $menu) $copy
            Assert-True ($r.Code -eq 0 -and -not (Test-Path $sb.Install) -and -not (Test-Path $sb.Uninstall)) "the older release's quiet uninstall: $($r.Out)"
        }
    }

    # AC-PKG-33: the decision by itself; that this computer passes, every other install here shows.
    It 'says_what_the_system_lacks' {
        $ast = [Management.Automation.Language.Parser]::ParseFile($ctx.Installer, [ref]$null, [ref]$null)
        $decide = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Get-SystemFault' }, $true)
        Assert-True ($null -ne $decide) 'no Get-SystemFault in install.ps1'
        . ([scriptblock]::Create($decide.Extent.Text))
        foreach ($build in 19044, 19045, 20348, 26100) {
            Assert-True (-not (Get-SystemFault $build 'AMD64')) "build $build is refused"
        }
        Assert-True ((Get-SystemFault 19043 'AMD64') -match 'too old .*build 19043.*22H2.*run this again') "19043: $(Get-SystemFault 19043 'AMD64')"
        Assert-True ((Get-SystemFault 26200 'ARM64') -match 'ARM64.*Intel or AMD') "ARM64: $(Get-SystemFault 26200 'ARM64')"
        Assert-True ((Get-SystemFault 26200 'x86') -match '64-bit') "x86: $(Get-SystemFault 26200 'x86')"
    }

    # AC-PKG-33: a first install, too, tries the programs before it says it is done; the codes are those seen on Windows 11 with
    # Smart App Control on (2026-12-27).
    It 'install_of_programs_that_do_not_run_changes_nothing' {
        $ast = [Management.Automation.Language.Parser]::ParseFile($ctx.Installer, [ref]$null, [ref]$null)
        $decide = $ast.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Test-Blocked' }, $true)
        Assert-True ($null -ne $decide) 'no Test-Blocked in install.ps1'
        . ([scriptblock]::Create($decide.Extent.Text))
        Assert-True (Test-Blocked 4551 -1) 'a program that a policy refused'
        Assert-True (Test-Blocked 1260 -1) 'a program that AppLocker refused'
        Assert-True (Test-Blocked $null 0xC0E90002) 'a program whose DLL a policy refused'
        foreach ($code in -1, 3, 0xC0000135) { Assert-True (-not (Test-Blocked $null $code)) "exit code $code is no policy" }
        Assert-True (-not (Test-Blocked 2 -1)) 'a missing file is no policy'
        Invoke-InShells 'norun' {
            $sb = $ctx.Sb
            $broken = New-Release (Join-Path $sb.Root 'rel1') 'v1' 'zookeepr.exe.broken'
            $r = Invoke-Installer @('-Archive', $broken.Zip)
            Assert-True ($r.Code -ne 0 -and $r.Out -match 'zookeepr does not run on this system: zookeepr\.exe: libnew\.dll not found') "no reason: $($r.Out)"
            Assert-True ($r.Out -notmatch 'installed to|started') "it said it was done: $($r.Out)"
            Assert-True (-not (Test-Path $sb.Install) -and -not (Test-Path $sb.Lnk) -and -not (Test-Path $sb.Uninstall)) 'something was installed'
            Assert-True ((Get-App).Count -eq 0) 'the app was started'
            # Over a version that runs: that one stays.
            $good = New-Release (Join-Path $sb.Root 'rel2') 'v2'
            $r = Invoke-Installer @('-Archive', $good.Zip, '-NoLaunch'); Assert-True ($r.Code -eq 0) "install failed: $($r.Out)"
            $before = Get-Snapshot $sb.Install
            $r = Invoke-Installer @('-Archive', $broken.Zip)
            Assert-True ($r.Code -ne 0 -and (Test-SameSnapshot $before (Get-Snapshot $sb.Install))) "the version that runs was touched: $($r.Out)"
            Assert-True (-not (Test-Path "$($sb.Install).old") -and -not (Test-Path "$($sb.Install).new")) 'a staging or backup dir was left'
        }
    }

    # AC-PKG-28
    It 'one_line_install' {
        Invoke-InShells 'oneline' {
            $sb = $ctx.Sb
            $rel = New-Release (Join-Path $sb.Root 'rel') 'v1'
            $text = "(Get-Content -Raw -LiteralPath '$($ctx.Installer)')"
            # `irm | iex` with nothing to download fails having changed nothing, and leaves the caller's session as it
            # was: no preference changed, no function defined.
            $probe = "try { $text | Invoke-Expression } catch { 'failed: ' + `$_.Exception.Message }; " +
                "'eap=' + `$ErrorActionPreference; 'fn=' + [bool](Get-Command Invoke-Install -ErrorAction SilentlyContinue)"
            $r = Invoke-Installer -Command $probe
            Assert-True ($r.Out -match 'failed: .*SHA256SUMS' -and $r.Out -match 'eap=Continue' -and $r.Out -match 'fn=False') "piped run: $($r.Out)"
            Assert-True (-not (Test-Path $sb.Install) -and -not (Test-Path $sb.Uninstall)) 'a failed piped run installed something'
            # The latest release: its SHA256SUMS names the zip, which is verified and installed.
            $piped = "& ([scriptblock]::Create($text)) -NoLaunch -RegistryRoot '$($sb.Reg)' -Wsl '$($sb.Wsl)'"
            $r = Invoke-Installer -Command $piped -Override @{ ZOOKEEPR_RELEASE_URL = $rel.Dir }
            Assert-True ($r.Code -eq 0 -and $r.Out -match 'SHA256 ok: zookeepr-0\.0\.1-windows-x86_64\.zip') "latest: $($r.Out)"
            Assert-True ((Test-Path (Join-Path $sb.Install 'install.ps1')) -and (Get-ItemProperty -LiteralPath $sb.Uninstall).DisplayVersion -ceq '0.0.1') 'latest not installed'
            Assert-True ((Get-Content -Raw (Join-Path $sb.Install 'install.ps1')) -ceq (Get-Content -Raw $ctx.Installer)) 'the installed uninstaller is not the piped script'
            # ZOOKEEPR_VERSION picks the release; one that is not there is refused and changes nothing.
            $r = Invoke-Installer -Command $piped -Override @{ ZOOKEEPR_RELEASE_URL = $rel.Dir; ZOOKEEPR_VERSION = 'v0.0.1' }
            Assert-True ($r.Code -eq 0) "ZOOKEEPR_VERSION install: $($r.Out)"
            $snap = Get-Snapshot $sb.Install
            $r = Invoke-Installer -Command $piped -Override @{ ZOOKEEPR_RELEASE_URL = $rel.Dir; ZOOKEEPR_VERSION = '9.9.9' }
            Assert-True ($r.Code -ne 0 -and $r.Out -match 'zookeepr-9\.9\.9-windows-x86_64\.zip') "a missing version: $($r.Out)"
            Tamper $rel.Zip
            $r = Invoke-Installer -Command $piped -Override @{ ZOOKEEPR_RELEASE_URL = $rel.Dir }
            Assert-True ($r.Code -ne 0 -and $r.Out -match 'SHA256') "a tampered latest zip: $($r.Out)"
            Assert-True (Test-SameSnapshot $snap (Get-Snapshot $sb.Install)) 'a refused download changed the install'
        }
    }
}
