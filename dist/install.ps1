<#
.SYNOPSIS
    zookeepr installer for Windows (M5.B2, D55; AC-PKG-07 ... AC-PKG-13). Per user, never elevated.

.DESCRIPTION
    Verifies the release zip against SHA256SUMS, expands it to %LOCALAPPDATA%\Programs\zookeepr, adds a Start-menu
    shortcut that carries the toast AppUserModelID "zookeepr.app" (the id the app raises its toasts under), and starts
    zookeepr-app.exe. It refuses while zookeepr-app.exe (or a zookeepr.exe) from the install directory is running; a
    native core runs from its own copy under %LOCALAPPDATA%\zookeepr\core and is left alone.

    The release comes from, first match wins:
      -Archive FILE    a zookeepr-<ver>-windows-x86_64.zip; its hash is looked up in SHA256SUMS (-Checksums, default:
                       the file beside the zip)
      -Version V       downloads that release's zip and SHA256SUMS (-BaseUrl overrides the GitHub release URL; a
                       local directory works too)
      a zip beside this script, with the SHA256SUMS beside it
      the extracted zip this script sits in (zookeepr-app.exe beside it): when <folder name>.zip and SHA256SUMS sit
                       beside the folder (or beside the folder holding it), that zip is verified and installed; otherwise there is nothing to verify, and
                       it says so

    PATH is changed only with -AddToPath (HKCU\Environment). -Uninstall removes the install directory, the shortcut,
    the HKCU Run value `zookeepr`, the toast registration and the PATH entry, and keeps %APPDATA%\zookeepr and
    %LOCALAPPDATA%\zookeepr; with -Purge it first runs `zookeepr.exe core stop` (this install's core, also when run in a
    terminal of another zookeepr instance), then deletes both as well.

.PARAMETER InstallDir
    Default %LOCALAPPDATA%\Programs\zookeepr.
.PARAMETER StartMenuDir
    Default %APPDATA%\Microsoft\Windows\Start Menu\Programs.
.PARAMETER RegistryRoot
    Where HKCU is: the default `HKCU:`. Testing points it at a scratch key.
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\install.ps1 -Archive .\zookeepr-0.1.0-windows-x86_64.zip
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\install.ps1 -Uninstall -Purge
#>
[CmdletBinding()]
param(
    [string]$Archive,
    [string]$Checksums,
    [string]$Version,
    [string]$BaseUrl,
    [switch]$AddToPath,
    [switch]$Uninstall,
    [switch]$Purge,
    [switch]$NoLaunch,
    [string]$InstallDir,
    [string]$StartMenuDir,
    [string]$RegistryRoot = 'HKCU:'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$script:Aumid = 'zookeepr.app'                     # vm::attention::AUMID
$script:ReleaseUrl = 'https://github.com/MojangPlsFix/zookeepr/releases/download'
$script:ShortcutName = 'zookeepr.lnk'
$script:RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run'
$script:AumidKey = 'Software\Classes\AppUserModelId\' + $script:Aumid   # vm::attention::AUMID_KEY

function Fail([string]$Message) { throw $Message }
function Say([string]$Message) { Write-Host "install.ps1: $Message" }

# ---- shell link with an AppUserModelID ------------------------------------------------------------------------------

if (-not ('Zookeepr.Install.Native' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

namespace Zookeepr.Install {
    [StructLayout(LayoutKind.Sequential)]
    public struct PropertyKey { public Guid fmtid; public uint pid; }

    [StructLayout(LayoutKind.Sequential)]
    public struct PropVariant { public ushort vt; public ushort r1; public ushort r2; public ushort r3; public IntPtr p; public IntPtr p2; }

    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore {
        [PreserveSig] int GetCount(out uint count);
        [PreserveSig] int GetAt(uint i, out PropertyKey key);
        [PreserveSig] int GetValue(ref PropertyKey key, out PropVariant value);
        [PreserveSig] int SetValue(ref PropertyKey key, ref PropVariant value);
        [PreserveSig] int Commit();
    }

    [ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IShellLinkW {
        void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder file, int max, IntPtr find, uint flags);
        void GetIDList(out IntPtr pidl);
        void SetIDList(IntPtr pidl);
        void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder name, int max);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string name);
        void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder dir, int max);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string dir);
        void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder args, int max);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string args);
        void GetHotkey(out short hotkey);
        void SetHotkey(short hotkey);
        void GetShowCmd(out int show);
        void SetShowCmd(int show);
        void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] System.Text.StringBuilder path, int max, out int icon);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string path, int icon);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string path, uint reserved);
        void Resolve(IntPtr hwnd, uint flags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string file);
    }

    [ComImport, Guid("0000010b-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPersistFile {
        void GetClassID(out Guid id);
        [PreserveSig] int IsDirty();
        void Load([MarshalAs(UnmanagedType.LPWStr)] string file, uint mode);
        void Save([MarshalAs(UnmanagedType.LPWStr)] string file, [MarshalAs(UnmanagedType.Bool)] bool remember);
        void SaveCompleted([MarshalAs(UnmanagedType.LPWStr)] string file);
        void GetCurFile([MarshalAs(UnmanagedType.LPWStr)] out string file);
    }

    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    class ShellLink { }

    public static class Native {
        const ushort VT_LPWSTR = 31;
        // System.AppUserModel.ID
        static PropertyKey AumidKey() { return new PropertyKey { fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), pid = 5 }; }

        [DllImport("ole32.dll")] static extern int PropVariantClear(ref PropVariant pv);
        [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint msg, UIntPtr wParam, string lParam, uint flags, uint timeout, out UIntPtr result);

        public static void CreateShortcut(string lnk, string target, string workDir, string icon, string description, string aumid) {
            object link = new ShellLink();
            try {
                IShellLinkW sl = (IShellLinkW)link;
                sl.SetPath(target);
                sl.SetWorkingDirectory(workDir);
                sl.SetIconLocation(icon, 0);
                sl.SetDescription(description);
                IPropertyStore store = (IPropertyStore)link;
                PropertyKey key = AumidKey();
                PropVariant pv = new PropVariant();
                pv.vt = VT_LPWSTR;
                pv.p = Marshal.StringToCoTaskMemUni(aumid);
                try {
                    Check(store.SetValue(ref key, ref pv), "SetValue(AppUserModel.ID)");
                    Check(store.Commit(), "Commit");
                } finally { PropVariantClear(ref pv); }
                ((IPersistFile)link).Save(lnk, true);
            } finally { Marshal.FinalReleaseComObject(link); }
        }

        // The AppUserModelID stored in a .lnk, or null.
        public static string ReadAumid(string lnk) {
            object link = new ShellLink();
            try {
                ((IPersistFile)link).Load(lnk, 0);
                IPropertyStore store = (IPropertyStore)link;
                PropertyKey key = AumidKey();
                PropVariant pv;
                Check(store.GetValue(ref key, out pv), "GetValue(AppUserModel.ID)");
                try { return pv.vt == VT_LPWSTR ? Marshal.PtrToStringUni(pv.p) : null; } finally { PropVariantClear(ref pv); }
            } finally { Marshal.FinalReleaseComObject(link); }
        }

        static void Check(int hr, string what) { if (hr < 0) Marshal.ThrowExceptionForHR(hr, new IntPtr(-1)); }

        // Tells running shells (Explorer, new terminals) that HKCU\Environment changed.
        public static void BroadcastEnvironmentChange() {
            UIntPtr result;
            SendMessageTimeout(new IntPtr(0xffff), 0x1A, UIntPtr.Zero, "Environment", 2, 5000, out result);
        }
    }
}
'@
}

# ---- paths and the registry ------------------------------------------------------------------------------------------

function Get-Locations {
    if (-not $env:LOCALAPPDATA -or -not $env:APPDATA) { Fail 'LOCALAPPDATA or APPDATA is not set' }
    $install = if ($InstallDir) { $InstallDir } else { Join-Path $env:LOCALAPPDATA 'Programs\zookeepr' }
    $menu = if ($StartMenuDir) { $StartMenuDir } else { Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs' }
    $install = [IO.Path]::GetFullPath($install).TrimEnd('\')
    [pscustomobject]@{
        Install  = $install
        Staging  = $install + '.new'
        Previous = $install + '.old'
        Shortcut = Join-Path ([IO.Path]::GetFullPath($menu)) $script:ShortcutName
        AppData  = Join-Path $env:APPDATA 'zookeepr'
        LocalData = Join-Path $env:LOCALAPPDATA 'zookeepr'
    }
}

function Test-Under([string]$Path, [string]$Dir) {
    if (-not $Path) { return $false }
    $Path.StartsWith($Dir.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)
}

function Get-RegKey([string]$Sub) { "$RegistryRoot\$Sub" }

# The raw (unexpanded) value and kind of a registry value, or $null.
function Get-RegRaw([string]$Sub, [string]$Name) {
    $key = Get-Item -LiteralPath (Get-RegKey $Sub) -ErrorAction SilentlyContinue
    if (-not $key -or $key.GetValueNames() -notcontains $Name) { return $null }
    [pscustomobject]@{
        Value = [string]$key.GetValue($Name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        Kind  = $key.GetValueKind($Name)
    }
}

function Set-RegRaw([string]$Sub, [string]$Name, [string]$Value, $Kind) {
    $path = Get-RegKey $Sub
    if (-not (Test-Path -LiteralPath $path)) { New-Item -Path $path -Force | Out-Null }
    Set-ItemProperty -LiteralPath $path -Name $Name -Value $Value -Type $Kind
}

function Notify-EnvironmentChange {
    # Only the real HKCU is watched by the shell.
    if ($RegistryRoot -eq 'HKCU:') { [Zookeepr.Install.Native]::BroadcastEnvironmentChange() }
}

function Same-Dir([string]$A, [string]$B) {
    $A.Trim().TrimEnd('\') -ieq $B.Trim().TrimEnd('\')
}

function Add-PathEntry([string]$Dir) {
    $raw = Get-RegRaw 'Environment' 'Path'
    $entries = if ($raw) { @($raw.Value -split ';') } else { @() }
    if (@($entries | Where-Object { Same-Dir $_ $Dir }).Count -gt 0) { Say "$Dir is already on your PATH"; return }
    $kind = if ($raw) { $raw.Kind } else { 'ExpandString' }
    $value = if ($raw -and $raw.Value) { $raw.Value.TrimEnd(';') + ';' + $Dir } else { $Dir }
    Set-RegRaw 'Environment' 'Path' $value $kind
    Notify-EnvironmentChange
    Say "added $Dir to your PATH (new terminals see it)"
}

function Remove-PathEntry([string]$Dir) {
    $raw = Get-RegRaw 'Environment' 'Path'
    if (-not $raw) { return }
    $entries = @($raw.Value -split ';')
    $kept = @($entries | Where-Object { -not (Same-Dir $_ $Dir) })
    if ($kept.Count -eq $entries.Count) { return }
    Set-RegRaw 'Environment' 'Path' ($kept -join ';') $raw.Kind
    Notify-EnvironmentChange
    Say "removed $Dir from your PATH"
}

# ---- running processes -----------------------------------------------------------------------------------------------

function Assert-NotRunning([string]$Dir) {
    $running = @(Get-Process -Name 'zookeepr-app', 'zookeepr' -ErrorAction SilentlyContinue |
        Where-Object { try { Test-Under $_.Path $Dir } catch { $false } })
    if ($running.Count -gt 0) {
        $first = $running[0]
        Fail ("$($first.ProcessName).exe is running from $Dir (pid $($first.Id)). Quit it first (tray icon, Quit), then run " +
            'install.ps1 again. A zookeepr core running from its own directory does not matter; it keeps its terminals.')
    }
}

# ---- release source --------------------------------------------------------------------------------------------------

function Get-Sha256Entry([string]$SumsFile, [string]$Name) {
    foreach ($line in Get-Content -LiteralPath $SumsFile) {
        if ($line -match '^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$' -and $Matches[2] -ieq $Name) { return $Matches[1].ToLowerInvariant() }
    }
    return $null
}

function Assert-Checksum([string]$File, [string]$SumsFile) {
    if (-not (Test-Path -LiteralPath $SumsFile -PathType Leaf)) {
        Fail "SHA256SUMS not found at $SumsFile (download it beside the zip, or pass -Checksums)"
    }
    $name = Split-Path -Leaf $File
    $want = Get-Sha256Entry $SumsFile $name
    if (-not $want) { Fail "SHA256SUMS lists no entry for $name" }
    $got = (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($got -ne $want) { Fail "SHA256 mismatch for ${name}: SHA256SUMS says $want, the file is $got. Nothing was installed." }
    Say "SHA256 ok: $name"
}

function Get-Remote([string]$Base, [string]$Name, [string]$To) {
    if ($Base -match '^https?://') {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        $old = $ProgressPreference; $ProgressPreference = 'SilentlyContinue'
        try { Invoke-WebRequest -UseBasicParsing -Uri ($Base.TrimEnd('/') + '/' + $Name) -OutFile $To }
        catch { Fail "cannot download $Name from ${Base}: $($_.Exception.Message)" }
        finally { $ProgressPreference = $old }
    } else {
        $dir = if ($Base -match '^file:') { ([Uri]$Base).LocalPath } else { $Base }
        $from = Join-Path $dir $Name
        if (-not (Test-Path -LiteralPath $from -PathType Leaf)) { Fail "$from not found" }
        Copy-Item -LiteralPath $from -Destination $To
    }
}

# Returns the folder holding the release files (zookeepr-app.exe at its top), extracted or copied to $Work.
function Get-Payload($Loc, [string]$Work) {
    $payload = $null
    $archive = $Archive
    $sums = $Checksums
    if (-not $archive -and $Version) {
        $v = $Version.TrimStart('v')
        $base = if ($BaseUrl) { $BaseUrl } else { "$script:ReleaseUrl/v$v" }
        $archive = Join-Path $Work "zookeepr-$v-windows-x86_64.zip"
        Say "downloading $(Split-Path -Leaf $archive) from $base"
        Get-Remote $base (Split-Path -Leaf $archive) $archive
        $sums = Join-Path $Work 'SHA256SUMS'
        Get-Remote $base 'SHA256SUMS' $sums
    }
    if (-not $archive -and $PSScriptRoot) {
        $zips = @(Get-ChildItem -LiteralPath $PSScriptRoot -Filter 'zookeepr-*-windows-x86_64.zip' -File)
        if ($zips.Count -gt 1) { Fail "several zips beside the script ($($zips.Name -join ', ')): pick one with -Archive" }
        if ($zips.Count -eq 1) { $archive = $zips[0].FullName }
        elseif (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'zookeepr-app.exe') -PathType Leaf) {
            # An unzipped release: its zip, if it sits beside the folder under the folder's name, is what gets
            # verified and installed.
            # (Explorer's Extract All nests the zip's own top-level folder one level deeper, hence two levels up.)
            $up = Split-Path -Parent $PSScriptRoot
            $found = $null
            foreach ($dir in @($up, $(if ($up) { Split-Path -Parent $up }))) {
                if (-not $dir) { continue }
                $candidate = Join-Path $dir ((Split-Path -Leaf $PSScriptRoot) + '.zip')
                if (Test-Path -LiteralPath $candidate -PathType Leaf) { $found = $candidate; break }
            }
            if ($found) { $archive = $found }
            else {
                Say "no zip beside the script or the folder: installing the extracted release in $PSScriptRoot without a checksum check"
                $payload = $PSScriptRoot
            }
        }
    }
    if (-not $archive -and -not $payload) { Fail 'no release to install: pass -Archive FILE or -Version V (see Get-Help .\install.ps1)' }

    if ($archive) {
        if (-not (Test-Path -LiteralPath $archive -PathType Leaf)) { Fail "archive $archive not found" }
        if (-not $sums) { $sums = Join-Path (Split-Path -Parent ([IO.Path]::GetFullPath($archive))) 'SHA256SUMS' }
        Assert-Checksum $archive $sums
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $x = Join-Path $Work 'x'
        [IO.Compression.ZipFile]::ExtractToDirectory([IO.Path]::GetFullPath($archive), $x)
        $payload = $x
        if (-not (Test-Path -LiteralPath (Join-Path $x 'zookeepr-app.exe'))) {
            $top = @(Get-ChildItem -LiteralPath $x -Directory)
            if ($top.Count -eq 1 -and (Test-Path -LiteralPath (Join-Path $top[0].FullName 'zookeepr-app.exe'))) { $payload = $top[0].FullName }
        }
    }
    $need = 'zookeepr-app.exe', 'zookeepr.exe', 'ghostty-vt.dll', 'conpty\conpty.dll', 'conpty\x64\OpenConsole.exe',
        'linux\zookeepr', 'icons\zookeepr.ico'
    foreach ($n in $need) {
        if (-not (Test-Path -LiteralPath (Join-Path $payload $n) -PathType Leaf)) { Fail "the release has no $n (is this a zookeepr windows zip?)" }
    }
    $payload
}

# ---- install / uninstall ---------------------------------------------------------------------------------------------

function Invoke-Install($Loc) {
    Assert-NotRunning $Loc.Install
    $parent = Split-Path -Parent $Loc.Install
    $work = Join-Path ([IO.Path]::GetTempPath()) ('zookeepr-install-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        $payload = Get-Payload $Loc $work
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
        if (Test-Path -LiteralPath $Loc.Staging) { Remove-Item -LiteralPath $Loc.Staging -Recurse -Force }
        if ($payload -eq $PSScriptRoot) {
            Copy-Item -LiteralPath $payload -Destination $Loc.Staging -Recurse
        } else {
            Move-Item -LiteralPath $payload -Destination $Loc.Staging
        }
        # Swap in: the old tree is renamed aside first, and put back if the new one cannot take its place.
        $hadOld = Test-Path -LiteralPath $Loc.Install
        if ($hadOld) {
            if (Test-Path -LiteralPath $Loc.Previous) { Remove-Item -LiteralPath $Loc.Previous -Recurse -Force }
            try { Move-Item -LiteralPath $Loc.Install -Destination $Loc.Previous }
            catch { Fail "cannot replace $($Loc.Install): $($_.Exception.Message). Close anything using files in it (Explorer, a terminal)." }
        }
        try { Move-Item -LiteralPath $Loc.Staging -Destination $Loc.Install }
        catch {
            if ($hadOld) { Move-Item -LiteralPath $Loc.Previous -Destination $Loc.Install }
            throw
        }
        if ($hadOld) {
            try { Remove-Item -LiteralPath $Loc.Previous -Recurse -Force }
            catch { Write-Warning "could not delete the previous version in $($Loc.Previous): $($_.Exception.Message)" }
        }
    } finally {
        Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $Loc.Staging) { Remove-Item -LiteralPath $Loc.Staging -Recurse -Force -ErrorAction SilentlyContinue }
    }
    Say "installed to $($Loc.Install)"

    $exe = Join-Path $Loc.Install 'zookeepr-app.exe'
    New-Item -ItemType Directory -Path (Split-Path -Parent $Loc.Shortcut) -Force | Out-Null
    [Zookeepr.Install.Native]::CreateShortcut($Loc.Shortcut, $exe, $Loc.Install, (Join-Path $Loc.Install 'icons\zookeepr.ico'),
        'zookeepr', $script:Aumid)
    Say "Start-menu shortcut: $($Loc.Shortcut)"

    if ($AddToPath) { Add-PathEntry $Loc.Install }
    else { Say 'PATH is unchanged (zookeepr is on PATH inside its own terminals); -AddToPath puts it on yours' }

    if ($NoLaunch) { return }
    Start-Process -FilePath $exe -WorkingDirectory $Loc.Install | Out-Null
    Say 'started zookeepr-app.exe'
}

function Remove-IfPresent([string]$Path) {
    if (Test-Path -LiteralPath $Path) {
        try { Remove-Item -LiteralPath $Path -Recurse -Force }
        catch { Fail "cannot remove ${Path}: $($_.Exception.Message)" }
        Say "removed $Path"
    }
}

function Invoke-Uninstall($Loc) {
    Assert-NotRunning $Loc.Install
    if ($Purge) {
        $cli = Join-Path $Loc.Install 'zookeepr.exe'
        if (Test-Path -LiteralPath $cli -PathType Leaf) {
            # A core that is not running makes this fail harmlessly. 20 s is more than a stop needs.
            try {
                # This install's core, never the one of the terminal this runs in (a dev instance's, for one).
                foreach ($name in 'ZOOKEEPR_SOCKET', 'ZOOKEEPR_TERMINAL_ID', 'ZOOKEEPR_ENV', 'ZOOKEEPR_BIN_DIR', 'ZOOKEEPR_HOME', 'ZOOKEEPR_STATE_DIR') {
                    Remove-Item "Env:$name" -ErrorAction SilentlyContinue
                }
                $p = Start-Process -FilePath $cli -ArgumentList 'core', 'stop' -WindowStyle Hidden -PassThru
                if (-not $p.WaitForExit(20000)) { $p.Kill(); Write-Warning 'zookeepr core stop did not finish in 20 s' }
            } catch { Write-Warning "zookeepr core stop: $($_.Exception.Message)" }
        }
    }
    Remove-IfPresent $Loc.Install
    Remove-IfPresent $Loc.Shortcut
    Remove-PathEntry $Loc.Install

    # The app's own registrations: the login entry, and the toast identity whose icon lives in the install dir.
    $run = Get-RegRaw $script:RunKey 'zookeepr'
    if ($run) {
        if (($run.Value -like "*$($Loc.Install)\*") -or (Test-Under $run.Value.Trim('"') $Loc.Install)) {
            Remove-ItemProperty -LiteralPath (Get-RegKey $script:RunKey) -Name 'zookeepr'
            Say 'removed the start-at-login entry'
        } else { Say "left the start-at-login entry (it starts $($run.Value), not this install)" }
    }
    $icon = Get-RegRaw $script:AumidKey 'IconUri'
    if ((Test-Path -LiteralPath (Get-RegKey $script:AumidKey)) -and (-not $icon -or (Test-Under $icon.Value $Loc.Install))) {
        Remove-Item -LiteralPath (Get-RegKey $script:AumidKey) -Recurse -Force
        Say 'removed the toast registration'
    }

    if ($Purge) {
        Remove-IfPresent $Loc.AppData
        Remove-IfPresent $Loc.LocalData
    } else {
        Say "kept your data: $($Loc.AppData) (config) and $($Loc.LocalData) (state, cores); -Uninstall -Purge deletes them"
    }
}

function Invoke-Main {
    if ($Purge -and -not $Uninstall) { Fail '-Purge goes with -Uninstall' }
    $loc = Get-Locations
    if ($Uninstall) { Invoke-Uninstall $loc } else { Invoke-Install $loc }
}

# Dot-sourcing (`. .\install.ps1`) only defines the functions.
if ($MyInvocation.InvocationName -eq '.') { return }

try {
    Invoke-Main
} catch {
    if ($PSCommandPath) {
        [Console]::Error.WriteLine("install.ps1: $($_.Exception.Message)")
        exit 1
    }
    throw
}
