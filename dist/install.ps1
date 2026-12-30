<#
.SYNOPSIS
    zookeepr installer and uninstaller for Windows (M5.B2, M5.B7, D55; AC-PKG-07 ... 13, 27, 28). Per user, never
    elevated.

.DESCRIPTION
    Verifies the release zip against SHA256SUMS, expands it to %LOCALAPPDATA%\Programs\zookeepr, adds a Start-menu
    shortcut with the toast AppUserModelID "zookeepr.app", registers zookeepr under "Installed apps" (HKCU; its
    Uninstall runs the installed copy of this script, the running script's own text whatever the zip bundles) and
    starts zookeepr-app.exe (from an administrator's PowerShell it only says to start it from the Start menu). It refuses while zookeepr-app.exe (or a zookeepr.exe) from the install directory runs; a
    native core runs from its own copy and is left alone.

    The one-line install (nothing it fetches carries a Mark of the Web):
      irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex
      & ([scriptblock]::Create((irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1))) -Version 0.1.0-alpha.7

    The release comes from, first match wins:
      -Archive FILE    a zookeepr-<ver>-windows-x86_64.zip, checked against SHA256SUMS (-Checksums, default: beside it)
      -Version V       downloads that release's zip and SHA256SUMS
      a zip beside this script, with the SHA256SUMS beside it
      the extracted zip this script sits in: <folder name>.zip and SHA256SUMS beside the folder (or one level up) are
                       verified and installed; without them the folder is installed unverified, which it says
      otherwise        downloads the release $env:ZOOKEEPR_VERSION names, else the latest (its SHA256SUMS names the zip)
    Downloads come from -BaseUrl, else $env:ZOOKEEPR_RELEASE_URL, else the GitHub release; a local directory works too.

    The install dir goes on your PATH (HKCU\Environment; every other entry stays as it is), so zookeepr is a command in every new
    terminal; with -NoPath it does not, or is taken off again, and the app's updates remember that. -AddToPath, which asked
    for it once, does nothing more. -Uninstall is refused in a terminal of the installed
    instance, which it would end; it stops zookeepr-app.exe (asking first when interactive), the cores and PTY holders (`zookeepr core stop --no-resume`) and removes zookeepr's setup of the
    agents, session hooks and skills (`zookeepr agent hooks remove`), natively and in each WSL distro with this install's core (best effort); then the install directory,
    the shortcut, the Installed apps entry, the Run value `zookeepr`, the toast registration and the PATH entry. It asks
    "Also delete settings and history?" (No by default; never with -Quiet or without a console): Yes, or -Purge, deletes
    %APPDATA%\zookeepr, %LOCALAPPDATA%\zookeepr (an isolated ZOOKEEPR_HOME instead, of which files that are not zookeepr's stay) and the zookeepr state in those
    distros too. The instance is the installed one: the ZOOKEEPR_* variables its Start-menu shortcut gets (the user's
    environment in the registry), never this process's, which in a zookeepr terminal name that terminal's instance.

.PARAMETER Update
    What the app's "Update now" runs: a folder holding the release's zip and SHA256SUMS. While the app is open it checks
    and unpacks the zip and runs the new programs' --version, then creates the file `ready` there. It waits until the
    app has quit, installs as the install in -InstallDir was made (its install-options.json) and starts
    zookeepr-app.exe again with its own environment. The previous version is deleted once the new app has kept running
    for a moment. When something fails, the previous version is put back and started, and the reason is in `error.txt`
    there.
.PARAMETER InstallDir
    Default %LOCALAPPDATA%\Programs\zookeepr.
.PARAMETER StartMenuDir
    Default %APPDATA%\Microsoft\Windows\Start Menu\Programs.
.PARAMETER Quiet
    With -Uninstall: asks nothing (a running app is stopped; data is kept unless -Purge).
.PARAMETER RegistryRoot
    Where HKCU is: the default `HKCU:`. Testing points it at a scratch key.
.PARAMETER Wsl
    The wsl.exe the uninstall runs. Testing points it at a stub.
.EXAMPLE
    irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\install.ps1 -Archive .\zookeepr-0.1.0-windows-x86_64.zip
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Programs\zookeepr\install.ps1" -Uninstall -Purge
#>
[CmdletBinding()]
param(
    [string]$Archive,
    [string]$Checksums,
    [string]$Version,
    [string]$BaseUrl,
    [switch]$AddToPath,
    [switch]$NoPath,
    [switch]$Uninstall,
    [switch]$Purge,
    [switch]$Quiet,
    [switch]$NoLaunch,
    [string]$Update,
    [string]$InstallDir,
    [string]$StartMenuDir,
    [string]$RegistryRoot = 'HKCU:',
    [string]$Wsl
)

# Its own scope: `irm | iex` runs this text in the caller's scope, whose preferences, strict mode and functions
# would otherwise change for the rest of the session.
& {
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$Aumid = 'zookeepr.app'                     # vm::attention::AUMID
$ReleaseUrl = 'https://github.com/MojangPlsFix/zookeepr/releases'
$ShortcutName = 'zookeepr.lnk'
$RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run'
$AumidKey = 'Software\Classes\AppUserModelId\' + $Aumid   # vm::attention::AUMID_KEY
$UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\zookeepr'
$OptionsFile = 'install-options.json'        # vm::update::OPTIONS_FILE
$UpdateMark = '.zookeepr-update'             # zookeepr_proto::release::MARK
if (-not $Wsl) { $Wsl = Join-Path $env:SystemRoot 'System32\wsl.exe' }
# A zookeepr terminal's variables: they name the core hosting it.
$TerminalVars = 'ZOOKEEPR_SOCKET', 'ZOOKEEPR_TERMINAL_ID', 'ZOOKEEPR_ENV', 'ZOOKEEPR_BIN_DIR'
# The variables that choose an instance (D52).
$InstanceVars = 'ZOOKEEPR_HOME', 'ZOOKEEPR_STATE_DIR', 'ZOOKEEPR_ALLOW_REAL_HOME', 'ZOOKEEPR_ALLOW_NETWORK'
# This script's text (from its file, `irm | iex` or a scriptblock): the installed uninstaller.
$SelfText = {}.Ast.Extent.StartScriptPosition.GetFullScript()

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

        [DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint mode);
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
        Shortcut = Join-Path ([IO.Path]::GetFullPath($menu).TrimEnd('\')) $ShortcutName
        AppData  = Join-Path $env:APPDATA 'zookeepr'
        LocalData = Join-Path $env:LOCALAPPDATA 'zookeepr'
        AppTold  = $false       # -Update has told the app to quit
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

function Set-RegRaw([string]$Sub, [string]$Name, $Value, $Kind) {
    $path = Get-RegKey $Sub
    if (-not (Test-Path -LiteralPath $path)) { New-Item -Path $path -Force | Out-Null }
    Set-ItemProperty -LiteralPath $path -Name $Name -Value $Value -Type $Kind
}

# The installed instance's variables: those its Start-menu shortcut and login entry start with, from the user's
# environment in the registry (else the machine's), relative paths against the install dir (the shortcut's working
# directory); the terminal variables unset ($null).
function Get-InstanceEnv([string]$Dir) {
    $vars = @{}
    foreach ($name in $TerminalVars) { $vars[$name] = $null }
    foreach ($name in $InstanceVars) {
        $raw = Get-RegRaw 'Environment' $name
        $v = if ($raw -and $raw.Kind -eq 'ExpandString') { [Environment]::ExpandEnvironmentVariables($raw.Value) }
            elseif ($raw) { $raw.Value }
            elseif ($RegistryRoot -eq 'HKCU:') { [Environment]::GetEnvironmentVariable($name, 'Machine') }
        if ($v -and $name -in 'ZOOKEEPR_HOME', 'ZOOKEEPR_STATE_DIR') { $v = [IO.Path]::GetFullPath([IO.Path]::Combine($Dir, $v)) }
        $vars[$name] = if ($v) { $v } else { $null }
    }
    $vars
}

function Test-Elevated {
    $me = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
    $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

# Runs $Body with this process's environment set to $Vars (Get-InstanceEnv), restored after: what $Body starts runs
# as the installed instance.
function Invoke-AsInstance([hashtable]$Vars, [scriptblock]$Body) {
    $saved = @{}
    foreach ($k in $Vars.Keys) { $saved[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $Vars[$k]) }
    try { & $Body } finally { foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) } }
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
    if (@($entries | Where-Object { Same-Dir ([Environment]::ExpandEnvironmentVariables($_)) $Dir }).Count -gt 0) { return }
    $kind = if ($raw) { $raw.Kind } else { 'ExpandString' }
    $value = if (-not $raw -or -not $raw.Value) { $Dir }
        elseif ($raw.Value.EndsWith(';')) { $raw.Value + $Dir }
        else { $raw.Value + ';' + $Dir }
    Set-RegRaw 'Environment' 'Path' $value $kind
    Notify-EnvironmentChange
    Say "added $Dir to your PATH: zookeepr is a command in every new terminal (-NoPath leaves it out)"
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

# The "Installed apps" entry (HKCU); its Uninstall runs the installed copy of this script.
function Register-Uninstall($Loc, [string]$Ver) {
    $shell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $cmd = "`"$shell`" -NoProfile -ExecutionPolicy Bypass -File `"$(Join-Path $Loc.Install 'install.ps1')`" -Uninstall " +
        "-InstallDir `"$($Loc.Install)`" -StartMenuDir `"$(Split-Path -Parent $Loc.Shortcut)`""
    $size = (Get-ChildItem -LiteralPath $Loc.Install -Recurse -File -Force | Measure-Object -Property Length -Sum).Sum
    $values = [ordered]@{
        DisplayName = 'zookeepr'; DisplayVersion = $Ver; Publisher = 'zookeepr contributors'
        InstallLocation = $Loc.Install; DisplayIcon = (Join-Path $Loc.Install 'icons\zookeepr.ico')
        UninstallString = $cmd; QuietUninstallString = "$cmd -Quiet"
    }
    foreach ($name in $values.Keys) { Set-RegRaw $UninstallKey $name $values[$name] 'String' }
    foreach ($name in 'NoModify', 'NoRepair') { Set-RegRaw $UninstallKey $name 1 'DWord' }
    Set-RegRaw $UninstallKey 'EstimatedSize' ([int][Math]::Ceiling($size / 1KB)) 'DWord'
    Say 'registered under Installed apps (Settings, Apps)'
}

# ---- processes -------------------------------------------------------------------------------------------------------

function Get-Running([string]$Dir) {
    @(Get-Process -Name 'zookeepr-app', 'zookeepr' -ErrorAction SilentlyContinue |
        Where-Object { try { Test-Under $_.Path $Dir } catch { $false } })
}

function Assert-NotRunning([string]$Dir) {
    $running = @(Get-Running $Dir)
    if ($running.Count -gt 0) {
        $first = $running[0]
        Fail ("$($first.ProcessName).exe is running from $Dir (pid $($first.Id)). Quit it first (tray icon, Quit), then run " +
            'install.ps1 again. A zookeepr core running from its own directory does not matter; it keeps its terminals.')
    }
}

# Whether someone can answer a question: a console on both ends, no -Quiet, no -NonInteractive.
function Test-Interactive {
    -not $Quiet -and [Environment]::UserInteractive -and -not [Console]::IsInputRedirected -and
        -not [Console]::IsOutputRedirected -and -not ([Environment]::GetCommandLineArgs() -match '^-noni')
}

function Ask([string]$Question) {
    try { (Read-Host "$Question [y/N]") -match '^\s*y' } catch { $false }
}

# Uninstall: stops what runs from the install dir, asking first when someone can answer.
function Stop-App([string]$Dir) {
    $running = @(Get-Running $Dir)
    if ($running.Count -eq 0) { return }
    if ((Test-Interactive) -and -not (Ask "zookeepr is running (pid $($running[0].Id)). Quit it and uninstall?")) {
        Fail 'zookeepr is still running; nothing was uninstalled'
    }
    foreach ($p in $running) {
        try { $p.Kill() } catch { if (-not $p.HasExited) { throw } }
        if (-not $p.WaitForExit(5000)) { Fail "$($p.ProcessName).exe (pid $($p.Id)) did not quit" }
    }
    Say 'stopped zookeepr'
}

# Runs $File (stdin $Stdin), killed after $Ms; returns its exit code (-1: killed or not started) and output.
function Invoke-Bounded([string]$File, [string[]]$Arguments, [int]$Ms, [string]$Stdin = $null, $Encoding = $null) {
    $psi = New-Object Diagnostics.ProcessStartInfo
    $psi.FileName = $File
    $psi.Arguments = ($Arguments | ForEach-Object { if ($_ -match '[\s"]' -or -not $_) { '"' + $_ + '"' } else { $_ } }) -join ' '
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.RedirectStandardInput = $null -ne $Stdin
    if ($Encoding) { $psi.StandardOutputEncoding = $Encoding; $psi.EnvironmentVariables.Remove('WSL_UTF8') }
    try { $p = [Diagnostics.Process]::Start($psi) } catch {
        $why = $_.Exception.GetBaseException()
        return @{ Code = -1; Out = $why.Message; Refused = $why.NativeErrorCode }
    }
    $out = $p.StandardOutput.ReadToEndAsync(); $err = $p.StandardError.ReadToEndAsync()
    if ($null -ne $Stdin) { $p.StandardInput.Write($Stdin); $p.StandardInput.Close() }
    if (-not $p.WaitForExit($Ms)) {
        try { $p.Kill() } catch {}
        return @{ Code = -1; Out = "$(Split-Path -Leaf $File) $($Arguments -join ' ') did not finish in $($Ms / 1000) s" }
    }
    $p.WaitForExit()
    @{ Code = $p.ExitCode; Out = ($out.Result + $err.Result).Trim() }
}

# ---- environments: cores, PTY holders, session hooks -----------------------------------------------------------------

# The instance's root in a WSL distro (relative to $HOME) and whether it is isolated: an isolated ZOOKEEPR_HOME has
# `.zookeepr-home/<FNV-1a 32 of its normalized full path>` (D52, D54; deploy::root).
function Get-WslRoot([string]$ZkHome) {
    if (-not $ZkHome) { return @('.local/share/zookeepr', '0') }
    $path = [IO.Path]::GetFullPath($ZkHome)
    if ($path.Length -gt 3) { $path = $path.TrimEnd('\') }
    [uint64]$h = 2166136261
    foreach ($b in [Text.Encoding]::UTF8.GetBytes($path.ToLowerInvariant())) {
        $h = ([uint64]($h -bxor [uint64]$b) * [uint64]16777619) % [uint64]4294967296
    }
    @(".zookeepr-home/$(([uint32]$h).ToString('x8'))", '1')
}

# `sh -s <stop|purge> <root> <isolated>` in a distro: `stop` exits 3 after stopping this install's core and hooks
# there (0: none); `purge` deletes the instance's files; both take the app's link in ~/.local/bin away. WSLENV may carry the caller's instance in: never used.
$WslScript = @'
main() {
    unset ZOOKEEPR_SOCKET ZOOKEEPR_TERMINAL_ID ZOOKEEPR_ENV ZOOKEEPR_BIN_DIR ZOOKEEPR_HOME ZOOKEEPR_STATE_DIR
    root=${HOME:?}/${2:?}
    bin=$root/bin/zookeepr
    case $1 in
    stop)
        [ -x "$bin" ] || { forget_command; exit 0; }
        [ "$3" = 1 ] && export ZOOKEEPR_HOME="$root"
        # Exit 2: a program from before 0.1.0-alpha.6, whose plain stop ends everything for good.
        "$bin" core stop --no-resume || { [ $? = 2 ] && "$bin" core stop; }
        "$bin" agent hooks remove
        forget_command
        exit 3 ;;
    purge)
        if [ "$3" = 1 ]; then
            clear_out "$root/state" && clear_out "$root" || exit 1
            exit 0
        fi
        clear_out "${XDG_STATE_HOME:-$HOME/.local/state}/zookeepr" &&
            clear_out "${XDG_CONFIG_HOME:-$HOME/.config}/zookeepr" || exit 1
        # A zookeepr of the distro's own, installed there with install.sh, stays; its cores go.
        if own; then
            for path in "$root"/core/* "$root"/core/.[!.]*; do
                if ours "core/${path##*/}" && [ -e "$path" ]; then drop "$path" || exit 1; fi
            done
            # What the app of an older version put in the place of its command.
            case $(readlink "$bin") in "$root/core"/*) drop "$bin" ;; esac
        else
            clear_out "$root" || exit 1
        fi
        forget_command ;;
    esac
}

# Whether a zookeepr of the distro's own is there, installed with install.sh or put there by hand.
own() { [ -e "$root/.install-manifest" ] || { [ -e "$bin" ] && [ ! -L "$bin" ]; }; }

# `zookeepr` in ~/.local/bin goes where it is the link that the app made to $bin (wsl-deploy.sh). Beside a zookeepr of the
# distro's own the same link is that one's, as long as it leads there.
forget_command() {
    link=$HOME/.local/bin/zookeepr
    if [ "$(readlink "$link")" != "$bin" ]; then return 0; fi
    if own && [ -e "$link" ]; then return 0; fi
    rm -f -- "${link:?}"
}

# ---- What zookeepr deletes (the same text in ssh-remove.sh, install.sh and install.ps1) ----

# Whether $1 is a name that zookeepr gives something in one of its folders.
ours() {
    case $1 in
        core.json* | workspace.json* | usage.json* | agent-versions.json* | setup.json* | errors.json* | app-errors.json* | tabs.json* | notes.json* | clones.json* | marks.json*) ;;
        ui.json* | config.toml* | core.log* | app.log* | holder.log* | core.lock | spawn.lock | errors.lock | app.lock) ;;
        harness-hooks-noticed | copilot-usage | terminal-bin | terminal-bin.new-* | zookeepr-toast.png) ;;
        update/zookeepr-* | update/.zookeepr-update | update/SHA256SUMS | update/unpack.* | update/install.*) ;;
        update/ready | update/error.txt) ;;
        files/t_* | files/.staging* | hooks/*.json* | hooks/lock | resume/programs | resume/*.json* | envs/*.json*) ;;
        core.sock | h-?????? | h-??????.json* | ask-????? | sl-t_*) ;;
        run/core.sock | run/h-?????? | run/h-??????.json* | run/ask-????? | run/sl-t_*) ;;
        core/newest | core/.newest-* | core/.tmp-* | core/.gc-* | core/[0-9]*.[0-9]*.[0-9]*-????????) ;;
        bin/zookeepr | bin/.zookeepr-* | bin/zookeepr.tmp.*) ;;
        *) return 1 ;;
    esac
}

# Whether the folder $1 stands where zookeepr makes its folders. Nothing else is in those.
usual() {
    case $1 in
        "$HOME/.local/share/zookeepr" | "$HOME/.local/state/zookeepr" | "$HOME/.config/zookeepr") ;;
        "/run/user/$(id -u)/zookeepr" | "$HOME/.zookeepr-home"/[!./]*) ;;
        *) return 1 ;;
    esac
}

# Takes zookeepr's folder $1 away, or fails. Where a link or an XDG variable of yours leads, files of yours may be in it
# too: there only what has a name of zookeepr's goes, and the folder itself when nothing else was in it.
clear_out() {
    for sub in '' core/ bin/ files/ hooks/ resume/ envs/ run/ update/; do
        for path in "$1/$sub"* "$1/$sub".[!.]*; do
            if ours "$sub${path##*/}" && { test -e "$path" || test -L "$path"; }; then drop "$path" || return; fi
        done
        if test -n "$sub" && test ! -L "$1/${sub%/}"; then rmdir -- "$1/${sub%/}" 2>/dev/null || :; fi
    done
    if test -L "$1"; then
        rmdir -- "$(readlink -f -- "$1")" 2>/dev/null || :
        drop "$1"
    elif usual "$1" && test -e "$1"; then
        drop "$1"
    else
        rmdir -- "$1" 2>/dev/null || :
    fi
}

# The only `rm` for more than one file, and the last thing here, so that no part of this text without the checks
# before it can delete. It refuses whatever is not zookeepr's, whoever asks.
drop() {
    case ${HOME:?} in /*) ;; *) return 1 ;; esac
    case $(cd -P -- "$HOME" && pwd) in / | // | '') return 1 ;; esac
    if ours 'a file of yours' || usual "$HOME"; then return 1; fi
    case ${1:?} in
        */../* | */..) return 1 ;;
        /*/zookeepr) usual "$1" || test -L "$1" || return 1 ;;
        /*/zookeepr/*) usual "$1" || ours "${1##*/zookeepr/}" || return 1 ;;
        *) usual "$1" || return 1 ;;
    esac
    rm -rf -- "${1:?}"
}

main "$@"
exit
'@ -replace "`r", ''

function Get-Distros {
    if (-not (Test-Path -LiteralPath $Wsl -PathType Leaf)) { return @() }
    $r = Invoke-Bounded $Wsl @('-l', '-q') 15000 -Encoding ([Text.Encoding]::Unicode)
    if ($r.Code -ne 0) { return @() }
    # Docker Desktop's distros never get a core (wsl.rs).
    @($r.Out -split "`r?`n" | ForEach-Object { $_.Trim([char]0, ' ', "`t") } | Where-Object { $_ -and $_ -notlike 'docker-desktop*' })
}

function Invoke-InDistro([string]$Distro, [string]$Mode, $Inst) {
    $root = Get-WslRoot $Inst.ZOOKEEPR_HOME
    $r = Invoke-Bounded $Wsl @('-d', $Distro, '--exec', '/bin/sh', '-s', $Mode, $root[0], $root[1]) 60000 $WslScript
    foreach ($line in @($r.Out -split "`r?`n" | Where-Object { $_ })) { Say "[$Distro] $line" }
    $r.Code
}

# Stopping the installed instance's ($Inst, Get-InstanceEnv) core ends its terminals, and with the one this runs in,
# the uninstall half done: refused there. That terminal names the instance's socket (ZOOKEEPR_SOCKET), and in
# ZOOKEEPR_BIN_DIR its state dir or a versioned copy.
function Assert-NotInOwnTerminal($Loc, $Inst) {
    if (-not $env:ZOOKEEPR_TERMINAL_ID) { return }
    $zkHome = $Inst.ZOOKEEPR_HOME
    $data = if ($zkHome) { $zkHome } else { $Loc.LocalData }
    $state = if ($zkHome) { Join-Path $zkHome 'state' } elseif ($Inst.ZOOKEEPR_STATE_DIR) { $Inst.ZOOKEEPR_STATE_DIR }
        else { $Loc.LocalData }
    $socket = Join-Path $(if ($zkHome) { $zkHome } else { $state }) 'run\core.sock'
    $bin = $env:ZOOKEEPR_BIN_DIR
    if (($env:ZOOKEEPR_SOCKET -and [IO.Path]::GetFullPath($env:ZOOKEEPR_SOCKET) -ieq [IO.Path]::GetFullPath($socket)) -or
        ($bin -and ((Same-Dir $bin (Join-Path $state 'terminal-bin')) -or (Test-Under $bin (Join-Path $data 'core'))))) {
        Fail ("uninstalling stops the core of this install, which ends the terminal it runs in ($env:ZOOKEEPR_TERMINAL_ID): " +
            'run it outside zookeepr (Settings, Apps); nothing was uninstalled')
    }
}

# Stops the installed instance's ($Inst, Get-InstanceEnv) cores and PTY holders and removes its hooks, natively and
# in each WSL distro with its core (best effort, bounded); returns those distros.
function Stop-Environments($Loc, $Inst) {
    $cli = Join-Path $Loc.Install 'zookeepr.exe'
    if (Test-Path -LiteralPath $cli -PathType Leaf) {
        Invoke-AsInstance $Inst {
            $r = Invoke-Bounded $cli @('core', 'stop', '--no-resume') 30000
            # A program from before 0.1.0-alpha.6 does not know the flag; its plain stop ends everything for good.
            if ($r.Code -eq 2) { $r = Invoke-Bounded $cli @('core', 'stop') 30000 }
            if ($r.Code -and $r.Out -like '*no core is running*') { Say 'no zookeepr core was running' }
            elseif ($r.Code) { Write-Warning "core stop failed, so a core or its terminals may still run: $($r.Out)" }
            # Without a core it stops the records itself, and says so on a line of its own when it cannot.
            $r.Out -split "`r?`n" | Where-Object { $_ -like '*the next start may bring terminals back*' } | ForEach-Object { Write-Warning $_ }
            $r = Invoke-Bounded $cli @('agent', 'hooks', 'remove') 30000
            if ($r.Out) { Say $r.Out }
            if ($r.Code) { Write-Warning "zookeepr agent hooks remove exited $($r.Code)" }
        }
    }
    @(foreach ($d in Get-Distros) { if ((Invoke-InDistro $d 'stop' $Inst) -eq 3) { $d } })
}

# ---- update --------------------------------------------------------------------------------------------------------------

# Where the install in $Dir put its shortcut and registry entries, and whether it was to stay off PATH, which an update keeps.
function Read-Options([string]$Dir) {
    $file = Join-Path $Dir $OptionsFile
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { Fail "$Dir was not installed by install.ps1 (it has no $OptionsFile)" }
    Get-Content -LiteralPath $file -Raw -Encoding UTF8 | ConvertFrom-Json
}

function Save-Options([string]$Dir, $Loc) {
    $options = @{ StartMenuDir = (Split-Path -Parent $Loc.Shortcut); RegistryRoot = $RegistryRoot; NoPath = [bool]$NoPath } | ConvertTo-Json
    [IO.File]::WriteAllText((Join-Path $Dir $OptionsFile), $options)
}

# Whether Windows' own rules kept a program from starting: $Refused is the error of the start (a system integrity policy,
# which is Smart App Control or App Control; or AppLocker), $Code the exit code where only a DLL of it was refused.
function Test-Blocked([int]$Refused, [int]$Code) {
    ($Refused -ge 4550 -and $Refused -le 4560) -or $Refused -eq 1260 -or (($Code -shr 16) -band 0xffff) -eq 0xC0E9
}

# The unpacked programs run on this system. `--version` opens no window and touches no state.
function Assert-Runs([string]$Dir) {
    # What these children inherit: a missing DLL is an exit code, not a dialog waiting for someone.
    $mode = [Zookeepr.Install.Native]::SetErrorMode(0x8003)
    try {
        foreach ($name in 'zookeepr-app.exe', 'zookeepr.exe') {
            $r = Invoke-Bounded (Join-Path $Dir $name) @('--version') 30000
            if ($r.Code -eq 0) { continue }
            if (Test-Blocked $r['Refused'] $r.Code) {
                Fail ("Windows blocked ${name}, so nothing was installed or changed. Smart App Control does that, or a rule of your " +
                    'company: they stop programs that are not signed and that Microsoft does not know, and zookeepr is not signed')
            }
            $said = if ($r.Out) { @($r.Out -split "`r?`n")[-1] } else { 'exit code 0x{0:X8}' -f $r.Code }
            Fail "$(if ($Update) { 'the new version of ' })zookeepr does not run on this system: ${name}: $said"
        }
    } finally { $null = [Zookeepr.Install.Native]::SetErrorMode($mode) }
}

# The new version is checked and unpacked: tells the app to quit, and waits until it and its bridges have.
function Wait-AppQuit($Loc) {
    [IO.File]::WriteAllText((Join-Path $Update 'ready'), '')
    $Loc.AppTold = $true
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    while (@(Get-Running $Loc.Install).Count -gt 0 -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 100 }
}

# The reason for the app, which shows it; the new one may have removed the folder already.
function Save-Failure([string]$Message) {
    # The app empties a marked folder, so one that has something in it is not marked here: it may be the user's.
    $empty = -not (Get-ChildItem -LiteralPath $Update -Force -ErrorAction SilentlyContinue)
    try {
        [IO.Directory]::CreateDirectory($Update) | Out-Null
        if ($empty) { [IO.File]::WriteAllText((Join-Path $Update $UpdateMark), '') }
        [IO.File]::WriteAllText((Join-Path $Update 'error.txt'), $Message)
    } catch { Write-Warning "cannot write error.txt: $($_.Exception.Message)" }
    Say $Message
}

function Test-AppRuns([string]$Dir) {
    @(Get-Running $Dir | Where-Object ProcessName -eq 'zookeepr-app').Count -gt 0
}

# Starts the updated app, which must keep running for a moment. One that ends well was quit, or found another running.
function Start-Updated([string]$Dir) {
    $app = Start-Process -FilePath (Join-Path $Dir 'zookeepr-app.exe') -WorkingDirectory $Dir -PassThru
    $null = $app.Handle          # keeps the exit code readable (Windows PowerShell 5.1)
    if ($app.WaitForExit(10000) -and $app.ExitCode -ne 0 -and -not (Test-AppRuns $Dir)) {
        Fail ('the new version ended right after its start (exit code 0x{0:X8})' -f $app.ExitCode)
    }
}

function Invoke-Update($Loc) {
    try { Invoke-Install $Loc; return } catch { $why = $_.Exception.Message }
    # An app that never quit is left alone. Nothing about the report, a full disk say, may keep it closed.
    try { Save-Failure $why } finally {
        if ($Loc.AppTold -and -not (Test-AppRuns $Loc.Install)) {
            # Still aside only when it could not be put back.
            $dir = if (Test-Path -LiteralPath $Loc.Previous) { $Loc.Previous } else { $Loc.Install }
            Start-Process -FilePath (Join-Path $dir 'zookeepr-app.exe') -WorkingDirectory $dir | Out-Null
        }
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

# Downloads SHA256SUMS and the zip of release $V (else the latest, whose SHA256SUMS names it) into $Work.
function Get-Release([string]$V, [string]$Work) {
    $v = $V.TrimStart('v')
    $base = if ($BaseUrl) { $BaseUrl } elseif ($env:ZOOKEEPR_RELEASE_URL) { $env:ZOOKEEPR_RELEASE_URL }
        elseif ($v) { "$ReleaseUrl/download/v$v" } else { "$ReleaseUrl/latest/download" }
    $sums = Join-Path $Work 'SHA256SUMS'
    Say "downloading $(if ($v) { "zookeepr $v" } else { 'the latest zookeepr' }) from $base"
    Get-Remote $base 'SHA256SUMS' $sums
    $name = "zookeepr-$v-windows-x86_64.zip"
    if (-not $v) {
        $names = @(Get-Content -LiteralPath $sums | ForEach-Object { if ($_ -match '^\s*[0-9a-fA-F]{64}\s+\*?(zookeepr-\S+-windows-x86_64\.zip)\s*$') { $Matches[1] } })
        if ($names.Count -ne 1) { Fail "SHA256SUMS at $base names $($names.Count) Windows zips, not one" }
        $name = $names[0]
    }
    $zip = Join-Path $Work $name
    Get-Remote $base $name $zip
    $zip
}

# The release's files (extracted to $Work, or the script's folder) and version (from the zip's or folder's name).
function Get-Payload($Loc, [string]$Work) {
    $payload = $null
    $archive = $Archive
    $sums = $Checksums
    if ($Update) {
        $zips = @(Get-ChildItem -LiteralPath $Update -Filter 'zookeepr-*-windows-x86_64.zip' -File)
        if ($zips.Count -ne 1) { Fail "$Update holds $($zips.Count) Windows zips, not one" }
        $archive = $zips[0].FullName
    }
    if (-not $archive -and $Version) { $archive = Get-Release $Version $Work; $sums = Join-Path $Work 'SHA256SUMS' }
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
    # Nothing local (`irm | iex` has no script folder): a download.
    if (-not $archive -and -not $payload) {
        $archive = Get-Release ([string]$env:ZOOKEEPR_VERSION) $Work
        $sums = Join-Path $Work 'SHA256SUMS'
    }

    $from = $payload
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
        $from = $archive
    }
    $need = 'zookeepr-app.exe', 'zookeepr.exe', 'ghostty-vt.dll', 'conpty\conpty.dll', 'conpty\x64\OpenConsole.exe',
        'linux\zookeepr', 'icons\zookeepr.ico', 'install.ps1'
    foreach ($n in $need) {
        if (-not (Test-Path -LiteralPath (Join-Path $payload $n) -PathType Leaf)) { Fail "the release has no $n (is this a zookeepr windows zip?)" }
    }
    $ver = if ((Split-Path -Leaf $from) -match '^zookeepr-(.+)-windows-x86_64(\.zip)?$') { $Matches[1] } else { '' }
    [pscustomobject]@{ Path = $payload; Version = $ver }
}

# ---- what is deleted -------------------------------------------------------------------------------------------------

# Deletes $Path with everything in it. A junction or link goes, and what it leads to stays.
function Remove-Tree([string]$Path) {
    $root = [IO.Path]::GetPathRoot([IO.Path]::GetFullPath($Path))
    if (Same-Dir $Path $root) { Fail "$Path is a drive, which is not zookeepr's to delete" }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item -is [IO.DirectoryInfo] -and -not (Test-Link $item)) {
        foreach ($child in @(Get-ChildItem -LiteralPath $item.FullName -Force)) { Remove-Tree $child.FullName }
    }
    if ($item.Attributes -band [IO.FileAttributes]::ReadOnly) {
        $item.Attributes = $item.Attributes -band -bnot [IO.FileAttributes]::ReadOnly
    }
    $item.Delete()
}

# By the kind of link: every folder in OneDrive is a reparse point too, and leads nowhere else.
function Test-Link($Item) { $Item.LinkType -in 'Junction', 'SymbolicLink' }

# What a release and this script put into an install dir: one that holds something else and no zookeepr is a folder of
# yours, given as -InstallDir by mistake.
$InstallNames = 'zookeepr*', 'ghostty-vt.dll', 'conpty', 'linux', 'icons', 'licenses', 'LICENSE*', 'THIRD-PARTY-NOTICES*',
    'install.ps1', $OptionsFile, 'VERSION.txt'

function Assert-OwnDirs($Loc) {
    foreach ($dir in $Loc.Install, $Loc.Staging, $Loc.Previous) {
        if (-not (Test-Path -LiteralPath $dir)) { continue }
        if (Test-Path -LiteralPath $dir -PathType Leaf) { Fail "$dir is a file: choose another -InstallDir" }
        if ((Test-Path -LiteralPath (Join-Path $dir 'zookeepr-app.exe') -PathType Leaf) -or
            (Test-Path -LiteralPath (Join-Path $dir $OptionsFile) -PathType Leaf)) { continue }
        foreach ($name in @(Get-ChildItem -LiteralPath $dir -Force | ForEach-Object { $_.Name })) {
            if (-not @($InstallNames | Where-Object { $name -like $_ })) {
                Fail "$dir holds files that are not zookeepr's ($name): nothing was changed; choose another -InstallDir"
            }
        }
    }
}

# The names zookeepr gives its files and folders below a settings or state folder (`ours` in $WslScript).
$OwnNames = 'core.json*', 'workspace.json*', 'usage.json*', 'agent-versions.json*', 'setup.json*', 'errors.json*',
    'app-errors.json*', 'tabs.json*', 'notes.json*', 'clones.json*', 'marks.json*', 'ui.json*', 'config.toml*', 'core.log*', 'app.log*', 'holder.log*', 'core.lock', 'spawn.lock',
    'errors.lock', 'app.lock', 'harness-hooks-noticed', 'copilot-usage', 'terminal-bin', 'terminal-bin.new-*', 'zookeepr-toast.png',
    'update\zookeepr-*', 'update\.zookeepr-update', 'update\SHA256SUMS', 'update\unpack.*', 'update\install.*',
    'update\ready', 'update\error.txt', 'files\t_*', 'files\.staging*', 'hooks\*.json*', 'hooks\lock', 'resume\programs',
    'resume\*.json*', 'envs\*.json*', 'core.sock', 'h-??????', 'h-??????.json*', 'run\core.sock', 'run\h-??????',
    'run\h-??????.json*', 'run\ask-?????', 'run\sl-t_*', 'core\newest', 'core\.tmp-*', 'core\.gc-*',
    'core\[0-9]*.[0-9]*.[0-9]*-????????', 'bin\zookeepr*', 'autostart\zookeepr*'

# Takes zookeepr's folder $Dir away. In one that ZOOKEEPR_HOME, ZOOKEEPR_STATE_DIR or a link puts elsewhere only what has
# one of $Names goes, and the folder itself when nothing else was in it.
function Clear-Owned([string]$Dir, $Loc, [string[]]$Names = $OwnNames) {
    if (-not (Test-Path -LiteralPath $Dir)) { return }
    $item = Get-Item -LiteralPath $Dir -Force
    $link = Test-Link $item
    if (-not $link -and ($Dir -in $Loc.AppData, $Loc.LocalData)) { Remove-IfPresent $Dir; return }
    foreach ($sub in @('') + @($Names | Where-Object { $_ -like '*\*' } | ForEach-Object { $_.Split('\')[0] } | Select-Object -Unique)) {
        $at = if ($sub) { Join-Path $Dir $sub } else { $Dir }
        if (-not (Test-Path -LiteralPath $at -PathType Container)) { continue }
        foreach ($child in @(Get-ChildItem -LiteralPath $at -Force)) {
            $name = if ($sub) { "$sub\$($child.Name)" } else { $child.Name }
            if (@($Names | Where-Object { $name -like $_ })) { Remove-IfPresent $child.FullName -Silent }
        }
        if ($sub -and -not @(Get-ChildItem -LiteralPath $at -Force)) { Remove-IfPresent $at -Silent }
    }
    if (-not @(Get-ChildItem -LiteralPath $Dir -Force)) {
        $target = if ($link) { @($item.Target)[0] }
        Remove-IfPresent $Dir
        if ($target -and [IO.Path]::IsPathRooted($target) -and (Test-Path -LiteralPath $target)) { Remove-IfPresent $target -Silent }
    } elseif ($link) {
        Say "removed zookeepr's files from $Dir; it is a link to a folder with others, which stay"
        Remove-IfPresent $Dir -Silent
    } else {
        Say "removed zookeepr's files from $Dir; it holds others, which stay"
    }
}

# ---- install / uninstall ---------------------------------------------------------------------------------------------

# Renames a directory. Windows refuses that while a file in it is open, as it still may be for a moment in a virus
# scanner or a program that has just ended.
function Move-Dir([string]$From, [string]$To) {
    $deadline = [DateTime]::UtcNow.AddSeconds(5)
    while ($true) {
        try { [IO.Directory]::Move($From, $To); return }
        catch {
            if ([DateTime]::UtcNow -ge $deadline) { throw $_.Exception.GetBaseException() }
            Start-Sleep -Milliseconds 100
        }
    }
}

# After a failed Switch-Version: the previous version and its Installed apps entry ($Entry, its DisplayVersion).
function Restore-Previous($Loc, $Entry) {
    if (-not (Test-Path -LiteralPath $Loc.Previous)) { return }
    if (Test-Path -LiteralPath $Loc.Install) { Move-Dir $Loc.Install $Loc.Staging }
    Move-Dir $Loc.Previous $Loc.Install
    if ($Entry) {
        try { Register-Uninstall $Loc $Entry.Value }
        catch { Write-Warning "the Installed apps entry may name the wrong version: $($_.Exception.Message)" }
    }
}

# Puts the staged version in place of the installed one. That one is only renamed aside until the last step, an update's
# start of the app included, and is put back when a step fails.
function Switch-Version($Loc, [string]$Version) {
    $entry = Get-RegRaw $UninstallKey 'DisplayVersion'
    if (Test-Path -LiteralPath $Loc.Install) {
        try { Move-Dir $Loc.Install $Loc.Previous }
        catch { Fail "cannot replace $($Loc.Install): $($_.Exception.Message). Close anything using files in it (Explorer, a terminal)." }
    }
    try {
        Move-Dir $Loc.Staging $Loc.Install
        Say "installed to $($Loc.Install)"
        New-Item -ItemType Directory -Path (Split-Path -Parent $Loc.Shortcut) -Force | Out-Null
        [Zookeepr.Install.Native]::CreateShortcut($Loc.Shortcut, (Join-Path $Loc.Install 'zookeepr-app.exe'), $Loc.Install,
            (Join-Path $Loc.Install 'icons\zookeepr.ico'), 'zookeepr', $Aumid)
        Say "Start-menu shortcut: $($Loc.Shortcut)"
        Register-Uninstall $Loc $Version
        if ($Update) { Start-Updated $Loc.Install }
    } catch {
        $why = $_.Exception.Message
        try { Restore-Previous $Loc $entry }
        catch { Fail "$why; the previous version could not be put back and is in $($Loc.Previous): $($_.Exception.Message)" }
        Fail $why
    }
    if (Test-Path -LiteralPath $Loc.Previous) {
        try { Remove-Tree $Loc.Previous }
        catch { Write-Warning "could not delete the previous version in $($Loc.Previous): $($_.Exception.Message)" }
    }
}

# Why zookeepr cannot run on Windows build $Build with a processor $Arch: what is missing and what to do; else nothing.
# Build 19044 (21H2) is the same system as 22H2, and the long-term edition of Windows 10 ends there.
function Get-SystemFault([int]$Build, [string]$Arch) {
    if ($Arch -ne 'AMD64') {
        "this computer has a processor of another kind ($Arch); zookeepr needs a 64-bit Intel or AMD one (x64); nothing was installed"
    } elseif ($Build -lt 19044) {
        "this Windows is too old for zookeepr (build $Build): update it to Windows 10 22H2, Windows 11 or Windows Server 2022, then run this again"
    }
}

# Of the computer, not of this PowerShell, which may be a 32-bit or an emulated one.
function Assert-System {
    $machine = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
    $arch = (Get-ItemProperty -LiteralPath $machine).PROCESSOR_ARCHITECTURE
    $fault = Get-SystemFault ([Environment]::OSVersion.Version.Build) $arch
    if ($fault) { Fail $fault }
}

function Invoke-Install($Loc) {
    if (-not $Update) { Assert-System }
    if (-not $Update) { Assert-NotRunning $Loc.Install }
    Assert-OwnDirs $Loc
    $parent = Split-Path -Parent $Loc.Install
    $work = Join-Path ([IO.Path]::GetTempPath()) ('zookeepr-install-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        $release = Get-Payload $Loc $work
        $payload = $release.Path
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
        if (Test-Path -LiteralPath $Loc.Staging) { Remove-Tree $Loc.Staging }
        if ($payload -eq $PSScriptRoot) {
            Copy-Item -LiteralPath $payload -Destination $Loc.Staging -Recurse
        } else {
            Move-Item -LiteralPath $payload -Destination $Loc.Staging
        }
        # The entry's uninstaller is this script: an older zip's install.ps1 knows neither -Quiet nor the entry.
        [IO.File]::WriteAllText((Join-Path $Loc.Staging 'install.ps1'), $SelfText, (New-Object Text.UTF8Encoding $true))
        Save-Options $Loc.Staging $Loc
        # Left by an install that could not delete it; without an install dir it is the only version there is.
        if ((Test-Path -LiteralPath $Loc.Install) -and (Test-Path -LiteralPath $Loc.Previous)) {
            Remove-Tree $Loc.Previous
        }
        # The last check, for an update while the app still runs: up to here a failure costs nothing.
        Assert-Runs $Loc.Staging
        if ($Update) {
            Wait-AppQuit $Loc
            Assert-NotRunning $Loc.Install
        }
        Switch-Version $Loc $release.Version
    } finally {
        foreach ($dir in $work, $Loc.Staging) {
            try { if (Test-Path -LiteralPath $dir) { Remove-Tree $dir } } catch {}
        }
    }
    # The new version is in place, and runs after an update: without the entry only its name is missing.
    try { if ($NoPath) { Remove-PathEntry $Loc.Install } else { Add-PathEntry $Loc.Install } }
    catch { Write-Warning "your PATH could not be changed: $($_.Exception.Message)" }
    if ($Update) { return }

    if ($NoLaunch) { return }
    # The app would run as administrator too, and its core refuses that (D45).
    if ((Test-Elevated) -and $env:ZOOKEEPR_ALLOW_ELEVATED -ne '1') {
        Say 'this PowerShell runs as administrator, which zookeepr does not: start zookeepr from the Start menu'
        return
    }
    $exe = Join-Path $Loc.Install 'zookeepr-app.exe'
    Invoke-AsInstance (Get-InstanceEnv $Loc.Install) { Start-Process -FilePath $exe -WorkingDirectory $Loc.Install | Out-Null }
    Say 'started zookeepr-app.exe'
}

# Removes a file or directory. As for Move-Dir, a file in it may still be held for a moment: `zookeepr.exe` has just run.
function Remove-IfPresent([string]$Path, [switch]$Silent) {
    if (Test-Path -LiteralPath $Path) {
        $deadline = [DateTime]::UtcNow.AddSeconds(5)
        while (Test-Path -LiteralPath $Path) {
            try { Remove-Tree $Path }
            catch {
                if ([DateTime]::UtcNow -ge $deadline) { Fail "cannot remove ${Path}: $($_.Exception.Message)" }
                Start-Sleep -Milliseconds 100
            }
        }
        if (-not $Silent) { Say "removed $Path" }
    }
}

function Invoke-Uninstall($Loc) {
    # Windows does not remove a directory that is a process's working directory, this one's included.
    $tmp = [IO.Path]::GetTempPath()
    Set-Location -LiteralPath $tmp
    [IO.Directory]::SetCurrentDirectory($tmp)
    $inst = Get-InstanceEnv $Loc.Install
    Assert-NotInOwnTerminal $Loc $inst
    Assert-OwnDirs $Loc
    Stop-App $Loc.Install
    $distros = @(Stop-Environments $Loc $inst)

    # Everything but this script first, so a failed uninstall keeps its Installed apps entry and can run again.
    if (Test-Path -LiteralPath $Loc.Install) {
        Get-ChildItem -LiteralPath $Loc.Install -Force | Where-Object Name -ne 'install.ps1' |
            ForEach-Object { Remove-IfPresent $_.FullName -Silent }
    }
    Remove-IfPresent $Loc.Shortcut
    Remove-PathEntry $Loc.Install

    # The app's own registrations: the login entry, and the toast identity whose icon lives in the install dir.
    $run = Get-RegRaw $RunKey 'zookeepr'
    if ($run) {
        if (($run.Value -like "*$($Loc.Install)\*") -or (Test-Under $run.Value.Trim('"') $Loc.Install)) {
            Remove-ItemProperty -LiteralPath (Get-RegKey $RunKey) -Name 'zookeepr'
            Say 'removed the start-at-login entry'
        } else { Say "left the start-at-login entry (it starts $($run.Value), not this install)" }
    }
    $icon = Get-RegRaw $AumidKey 'IconUri'
    if ((Test-Path -LiteralPath (Get-RegKey $AumidKey)) -and (-not $icon -or (Test-Under $icon.Value $Loc.Install))) {
        Remove-Item -LiteralPath (Get-RegKey $AumidKey) -Recurse -Force
        Say 'removed the toast registration'
    }
    $entry = Get-RegRaw $UninstallKey 'InstallLocation'
    if ($entry -and (Same-Dir $entry.Value $Loc.Install)) {
        Remove-Item -LiteralPath (Get-RegKey $UninstallKey) -Recurse -Force
        Say 'removed the Installed apps entry'
    }
    Remove-IfPresent $Loc.Install

    # The instance's settings and state: an isolated home, else the default dirs and a state dir of its own.
    $data = if ($inst.ZOOKEEPR_HOME) { @($inst.ZOOKEEPR_HOME) }
        else { @(@($Loc.AppData, $Loc.LocalData, $inst.ZOOKEEPR_STATE_DIR) | Where-Object { $_ }) }
    $purge = $Purge -or ((Test-Interactive) -and (Ask 'Also delete settings and history?'))
    if ($purge) {
        if ($inst.ZOOKEEPR_HOME) {
            foreach ($sub in 'state', 'config') { Clear-Owned (Join-Path $inst.ZOOKEEPR_HOME $sub) $Loc }
            # zookeepr writes nothing else beside those two.
            Clear-Owned $inst.ZOOKEEPR_HOME $Loc @($OwnNames | Where-Object { $_ -match '^(core|run|bin|autostart)\\' })
        } else {
            foreach ($dir in $data) { Clear-Owned $dir $Loc }
        }
        foreach ($d in $distros) {
            if ((Invoke-InDistro $d 'purge' $inst) -eq 0) { Say "[$d] removed the zookeepr state" }
            else { Write-Warning "[$d] the zookeepr state could not be removed" }
        }
    } else {
        Say "kept your data: $($data -join ', '); -Uninstall -Purge deletes it"
    }
    Say 'zookeepr is uninstalled'
}

function Invoke-Main {
    if ($Purge -and -not $Uninstall) { Fail '-Purge goes with -Uninstall' }
    if ($Update) {
        Invoke-Update (Get-Locations)
        return
    }
    $loc = Get-Locations
    if ($Uninstall) { Invoke-Uninstall $loc } else { Invoke-Install $loc }
}

try {
    if ($Update) {
        if ($Uninstall -or -not $InstallDir) { Fail '-Update goes with -InstallDir and not with -Uninstall' }
        # In this scope, where every function reads them.
        $options = Read-Options $InstallDir
        $StartMenuDir = $options.StartMenuDir
        $RegistryRoot = $options.RegistryRoot
        # An install from before 0.1.0-alpha.8 does not say.
        $said = $options.PSObject.Properties['NoPath']
        $NoPath = [bool]($said -and $said.Value)
    }
    Invoke-Main
} catch {
    if ($Update) { Save-Failure $_.Exception.Message }
    if ($Uninstall -and (Test-Interactive)) {
        # The Installed apps console closes on exit: keep the reason readable.
        Write-Host "install.ps1: $($_.Exception.Message)"
        try { Read-Host 'Press Enter to close' | Out-Null } catch {}
    }
    if ($PSCommandPath) {
        [Console]::Error.WriteLine("install.ps1: $($_.Exception.Message)")
        exit 1
    }
    throw
}
}
