# Runs a cmd.exe command line on a desktop of its own (`ci/win.sh run`): `CreateDesktop`, and the desktop's name in the
# STARTUPINFO, which every process started from there inherits. What a test opens there, whoever sits at the computer does
# not see, and it cannot take the focus. The desktop goes with its last process.
#   ci/win-desktop.ps1 -Command LINE       ends with the exit code of LINE
# There is no taskbar there: a test that needs one says so (`skip_without("taskbar")`), and runs on the user's desktop with
# `ci/win.sh run --on-my-desktop …`. Explorer, notifications and the clipboard belong to the session, not to a desktop: this
# keeps nothing of theirs away from the user.
param([Parameter(Mandatory)][string]$Command)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public static class OwnDesktop {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct StartupInfo {
        public int cb;
        public string reserved, desktop, title;
        public int x, y, xSize, ySize, xChars, yChars, fill, flags;
        public short showWindow, reserved2;
        public IntPtr reserved3, stdIn, stdOut, stdErr;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct ProcessInformation {
        public IntPtr process, thread;
        public int processId, threadId;
    }

    const uint GENERIC_ALL = 0x10000000;
    const int STARTF_USESTDHANDLES = 0x100;
    const int HANDLE_FLAG_INHERIT = 1;

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateDesktopW(string name, IntPtr device, IntPtr mode, uint flags, uint access, IntPtr security);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string app, StringBuilder line, IntPtr process, IntPtr thread, bool inherit, uint flags,
        IntPtr environment, string directory, ref StartupInfo startup, out ProcessInformation started);
    [DllImport("kernel32.dll")]
    static extern IntPtr GetStdHandle(int which);
    [DllImport("kernel32.dll")]
    static extern bool SetHandleInformation(IntPtr handle, int mask, int flags);
    [DllImport("kernel32.dll")]
    static extern uint WaitForSingleObject(IntPtr handle, uint ms);
    [DllImport("kernel32.dll")]
    static extern bool GetExitCodeProcess(IntPtr process, out int code);

    static IntPtr Std(int which) {
        IntPtr handle = GetStdHandle(which);
        SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
        return handle;
    }

    public static int Run(string command) {
        string name = "zk-tests-" + System.Diagnostics.Process.GetCurrentProcess().Id;
        // Open until this process ends.
        if (CreateDesktopW(name, IntPtr.Zero, IntPtr.Zero, 0, GENERIC_ALL, IntPtr.Zero) == IntPtr.Zero)
            throw new Win32Exception();
        var startup = new StartupInfo();
        startup.cb = Marshal.SizeOf(typeof(StartupInfo));
        startup.desktop = "WinSta0\\" + name;
        startup.flags = STARTF_USESTDHANDLES;
        startup.stdIn = Std(-10);
        startup.stdOut = Std(-11);
        startup.stdErr = Std(-12);
        string shell = Environment.GetEnvironmentVariable("ComSpec");
        var line = new StringBuilder("\"" + shell + "\" /d /c " + command);
        ProcessInformation started;
        if (!CreateProcessW(shell, line, IntPtr.Zero, IntPtr.Zero, true, 0, IntPtr.Zero, null, ref startup, out started))
            throw new Win32Exception();
        WaitForSingleObject(started.process, 0xFFFFFFFF);
        int code;
        GetExitCodeProcess(started.process, out code);
        return code;
    }
}
'@
# `-ExecutionPolicy Bypass` of this PowerShell would reach the ones the tests start.
Remove-Item Env:PSExecutionPolicyPreference -ErrorAction SilentlyContinue
exit [OwnDesktop]::Run($Command)
