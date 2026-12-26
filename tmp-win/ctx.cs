// Throwaway probe of the Windows server spike: says what a process is (session, token, job, station) and tries its credentials.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Management;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;
using System.Threading;

static class Ctx {
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool IsProcessInJob(IntPtr p, IntPtr j, out bool r);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool QueryInformationJobObject(IntPtr j, int c, byte[] b, int n, IntPtr r);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] static extern IntPtr GetConsoleWindow();
    [DllImport("kernel32.dll")] static extern uint GetConsoleCP();
    [DllImport("user32.dll")] static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(int t);
    [DllImport("kernel32.dll")] static extern int GetCurrentThreadId();
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool GetUserObjectInformationW(IntPtr h, int i, StringBuilder b, int n, out int need);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool GetTokenInformation(IntPtr t, int c, byte[] b, int n, out int need);
    [DllImport("secur32.dll")] static extern int LsaGetLogonSessionData(ref long luid, out IntPtr data);
    [DllImport("secur32.dll")] static extern int LsaFreeReturnBuffer(IntPtr p);

    [StructLayout(LayoutKind.Sequential)] struct LsaStr { public ushort len, max; public IntPtr buf; }
    [StructLayout(LayoutKind.Sequential)] struct LogonData {
        public uint size; public long luid; public LsaStr user, domain, package; public uint type, session; public IntPtr sid; public long time;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct SI {
        public int cb; public string r, desktop, title; public int x, y, xs, ys, xc, yc, fill, flags; public short show, r2; public IntPtr r3, i, o, e;
    }
    [StructLayout(LayoutKind.Sequential)] struct PI { public IntPtr p, t; public int pid, tid; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string app, StringBuilder line, IntPtr a, IntPtr b, bool inherit, uint flags, IntPtr env, string dir, ref SI si, out PI pi);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Cred {
        public uint flags, type; public string target, comment; public long written; public uint size; public IntPtr blob; public uint persist, attrs; public IntPtr attr; public string alias, user;
    }
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredWriteW(ref Cred c, uint f);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredReadW(string t, uint type, uint f, out IntPtr c);
    [DllImport("advapi32.dll")] static extern void CredFree(IntPtr c);

    [DllImport("advapi32.dll", SetLastError = true)] static extern bool OpenProcessToken(IntPtr p, uint a, out IntPtr t);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool CreateRestrictedToken(IntPtr t, uint f, int a, IntPtr b, int c, IntPtr d, int e, IntPtr g, out IntPtr n);
    [DllImport("advapi32.dll", SetLastError = true)] static extern bool SetTokenInformation(IntPtr t, int c, IntPtr b, int n);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool ConvertStringSidToSidW(string s, out IntPtr sid);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessAsUserW(IntPtr t, string app, StringBuilder line, IntPtr a, IntPtr b, bool inherit, uint flags, IntPtr env, string dir, ref SI si, out PI pi);
    [DllImport("kernel32.dll")] static extern IntPtr GetStdHandle(int n);
    [DllImport("kernel32.dll")] static extern bool SetHandleInformation(IntPtr h, int m, int f);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [StructLayout(LayoutKind.Sequential)] struct Label { public IntPtr sid; public uint attr; }

    // Runs a command with this token's LUA_TOKEN copy (administrator groups for denying only, few privileges, medium integrity).
    static int Lua(string line, bool wait) {
        IntPtr t, n, sid; PI pi; var si = new SI(); si.cb = Marshal.SizeOf(typeof(SI));
        if (!OpenProcessToken(GetCurrentProcess(), 0xF01FF, out t)) { Console.WriteLine("open token FAIL " + Marshal.GetLastWin32Error()); return 1; }
        if (!CreateRestrictedToken(t, 4, 0, IntPtr.Zero, 0, IntPtr.Zero, 0, IntPtr.Zero, out n)) { Console.WriteLine("restrict FAIL " + Marshal.GetLastWin32Error()); return 1; }
        ConvertStringSidToSidW("S-1-16-8192", out sid);
        var l = new Label { sid = sid, attr = 0x20 }; IntPtr p = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(Label))); Marshal.StructureToPtr(l, p, false);
        if (!SetTokenInformation(n, 25, p, Marshal.SizeOf(typeof(Label)) + 12)) Console.WriteLine("integrity FAIL " + Marshal.GetLastWin32Error());
        // An administrator's token gives what it makes to Administrators; the filtered one could then not open its own children.
        IntPtr me; ConvertStringSidToSidW(WindowsIdentity.GetCurrent().User.Value, out me);
        IntPtr own = Marshal.AllocHGlobal(IntPtr.Size); Marshal.WriteIntPtr(own, me);
        if (!SetTokenInformation(n, 4, own, IntPtr.Size)) Console.WriteLine("owner FAIL " + Marshal.GetLastWin32Error());
        var acl = new System.Security.AccessControl.RawAcl(2, 2);
        foreach (var who in new[] { WindowsIdentity.GetCurrent().User, new SecurityIdentifier("S-1-5-18") })
            acl.InsertAce(0, new System.Security.AccessControl.CommonAce(0, System.Security.AccessControl.AceQualifier.AccessAllowed, 0x10000000, who, false, null));
        var raw = new byte[acl.BinaryLength]; acl.GetBinaryForm(raw, 0); IntPtr dacl = Marshal.AllocHGlobal(raw.Length); Marshal.Copy(raw, 0, dacl, raw.Length);
        IntPtr info = Marshal.AllocHGlobal(IntPtr.Size); Marshal.WriteIntPtr(info, dacl);
        if (!SetTokenInformation(n, 6, info, IntPtr.Size)) Console.WriteLine("default dacl FAIL " + Marshal.GetLastWin32Error());
        if (wait) { si.flags = 0x100; si.i = GetStdHandle(-10); si.o = GetStdHandle(-11); si.e = GetStdHandle(-12); foreach (var h in new[] { si.i, si.o, si.e }) SetHandleInformation(h, 1, 1); }
        if (!CreateProcessAsUserW(n, null, new StringBuilder(line), IntPtr.Zero, IntPtr.Zero, wait, wait ? 0u : 0x01000008u, IntPtr.Zero, null, ref si, out pi)) { Console.WriteLine("create FAIL " + Marshal.GetLastWin32Error()); return 1; }
        if (wait) WaitForSingleObject(pi.p, 60000); else Console.WriteLine("lua pid " + pi.pid);
        return 0;
    }
    static byte[] Token(IntPtr t, int c) {
        int need; GetTokenInformation(t, c, null, 0, out need);
        var b = new byte[need == 0 ? 4 : need];
        return GetTokenInformation(t, c, b, b.Length, out need) ? b : null;
    }
    static string Str(LsaStr s) { return s.buf == IntPtr.Zero ? "" : Marshal.PtrToStringUni(s.buf, s.len / 2); }
    static string Obj(IntPtr h) { var b = new StringBuilder(256); int n; return GetUserObjectInformationW(h, 2, b, 512, out n) ? b.ToString() : "err" + Marshal.GetLastWin32Error(); }

    static string Show() {
        var o = new StringBuilder();
        Action<string, object> say = (k, v) => o.Append("  ").Append(k).Append('=').Append(v).Append("\r\n");
        var me = Process.GetCurrentProcess();
        var id = WindowsIdentity.GetCurrent();
        say("user", id.Name + " " + id.User);
        say("pid", me.Id); say("session", me.SessionId);
        var type = Token(id.Token, 18); var elev = Token(id.Token, 20); 
        say("elevated", elev == null ? "?" : (elev[0] != 0).ToString());
        say("elevation_type", new[] { "?", "default (no split token)", "full (split token exists)", "limited (filtered)" }[type == null ? 0 : type[0]]);
        var g = new List<string>();
        foreach (var r in id.Groups) {
            string s = r.Value, n = s == "S-1-5-2" ? "NETWORK" : s == "S-1-5-3" ? "BATCH" : s == "S-1-5-4" ? "INTERACTIVE" : s == "S-1-5-6" ? "SERVICE" : s == "S-1-5-14" ? "REMOTE_INTERACTIVE" : s == "S-1-2-1" ? "CONSOLE" : s == "S-1-5-32-544" ? "ADMINISTRATORS" : s == "S-1-5-113" ? "LOCAL_ACCOUNT" : s == "S-1-5-114" ? "LOCAL_ADMIN_ACCOUNT" : s == "S-1-2-0" ? "LOCAL" : null;
            if (n != null) g.Add(n);
        }
        say("groups", string.Join(",", g.ToArray()));
        say("admin_enabled", new WindowsPrincipal(id).IsInRole(WindowsBuiltInRole.Administrator));
        var stat = Token(id.Token, 10); long luid = BitConverter.ToInt64(stat, 8);
        IntPtr d; int st = LsaGetLogonSessionData(ref luid, out d);
        if (st == 0) { var l = (LogonData)Marshal.PtrToStructure(d, typeof(LogonData)); say("logon", "luid=" + luid.ToString("x") + " type=" + l.type + " package=" + Str(l.package) + " lsa_session=" + l.session); LsaFreeReturnBuffer(d); }
        else say("logon", "luid=" + luid.ToString("x") + " status=" + st.ToString("x"));
        var il = Token(id.Token, 25); // SID_AND_ATTRIBUTES then the SID
        say("integrity", il == null ? "?" : "0x" + BitConverter.ToInt32(il, il.Length - 4).ToString("x"));
        bool inJob; IsProcessInJob(GetCurrentProcess(), IntPtr.Zero, out inJob);
        var lim = new byte[144];
        say("job", !inJob ? "none" : QueryInformationJobObject(IntPtr.Zero, 9, lim, 144, IntPtr.Zero) ? Limits(BitConverter.ToInt32(lim, 16)) : "err" + Marshal.GetLastWin32Error());
        say("station", Obj(GetProcessWindowStation()) + "\\" + Obj(GetThreadDesktop(GetCurrentThreadId())));
        say("console_cp", GetConsoleCP());
        try { using (var m = new ManagementObject("win32_process.handle='" + me.Id + "'")) { m.Get(); int pp = Convert.ToInt32(m["ParentProcessId"]); string pn; try { pn = Process.GetProcessById(pp).ProcessName; } catch { pn = "gone"; } say("parent", pp + " " + pn); } } catch (Exception e) { say("parent", "wmi: " + e.Message.Trim()); }
        say("dpapi", Dpapi()); 
        say("cred_session", CredTry("zk-spike-session", 1)); say("cred_local", CredTry("zk-spike-local", 2)); say("cred_enterprise", CredTry("zk-spike-ent", 3));
        foreach (var k in new[] { "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "HOME", "SESSIONNAME", "SSH_CONNECTION", "PROCESSOR_ARCHITECTURE", "ComSpec", "PSModulePath", "ZOOKEEPR_HOME", "PATH" }) say("env." + k, Environment.GetEnvironmentVariable(k));
        say("cwd", Environment.CurrentDirectory);
        return o.ToString();
    }
    static string Limits(int f) {
        var s = "0x" + f.ToString("x");
        if ((f & 0x2000) != 0) s += " KILL_ON_JOB_CLOSE"; if ((f & 0x800) != 0) s += " BREAKAWAY_OK"; if ((f & 0x1000) != 0) s += " SILENT_BREAKAWAY_OK";
        return s;
    }
    static string Dpapi() {
        try { var b = ProtectedData.Protect(new byte[] { 1, 2, 3 }, null, DataProtectionScope.CurrentUser); return ProtectedData.Unprotect(b, null, DataProtectionScope.CurrentUser).Length == 3 ? "ok" : "wrong"; }
        catch (Exception e) { return "FAIL " + e.Message.Trim() + " " + (Marshal.GetHRForException(e)).ToString("x"); }
    }
    static string CredTry(string name, uint persist) {
        var blob = Encoding.Unicode.GetBytes("standin"); IntPtr p = Marshal.AllocHGlobal(blob.Length); Marshal.Copy(blob, 0, p, blob.Length);
        var c = new Cred { type = 1, target = name, size = (uint)blob.Length, blob = p, persist = persist, user = "nobody" };
        if (!CredWriteW(ref c, 0)) return "write FAIL " + Marshal.GetLastWin32Error() + " " + new Win32Exception(Marshal.GetLastWin32Error()).Message;
        return "write ok, " + CredGet(name);
    }
    static string CredGet(string name) {
        IntPtr p; if (!CredReadW(name, 1, 0, out p)) return "read FAIL " + Marshal.GetLastWin32Error() + " " + new Win32Exception(Marshal.GetLastWin32Error()).Message;
        var c = (Cred)Marshal.PtrToStructure(p, typeof(Cred)); var s = Marshal.PtrToStringUni(c.blob, (int)c.size / 2); CredFree(p); return "read ok " + s;
    }
    // The rest of the command line after `skip` arguments, as it was written.
    static string Rest(string[] a, int from) { var s = new StringBuilder(); for (int i = from; i < a.Length; i++) { if (i > from) s.Append(' '); s.Append(a[i].IndexOf(' ') >= 0 ? "\"" + a[i] + "\"" : a[i]); } return s.ToString(); }

    static int Main(string[] a) {
        string pass = Environment.GetEnvironmentVariable("ZK_PW");
        if (Process.GetCurrentProcess().ProcessName == "askpass") { Console.WriteLine(pass); return 0; }
        string m = a.Length > 0 ? a[0] : "show";
        if (m == "show") { Console.Write(Show()); return 0; }
        if (m == "beat") {
            File.WriteAllText(a[1], "BEAT\r\n" + Show());
            for (int i = 0; i < int.Parse(a[2]); i++) { Thread.Sleep(1000); try { File.WriteAllText(a[1] + ".beat", i + " " + DateTime.UtcNow.ToString("HH:mm:ss")); } catch { } }
            return 0;
        }
        if (m == "start") {
            uint f = a[1] == "inherit" ? 0u : a[1] == "detached" ? 8u : a[1] == "breakaway" ? 0x01000000u : 0x01000008u;
            var si = new SI(); si.cb = Marshal.SizeOf(typeof(SI)); PI pi;
            if (!CreateProcessW(null, new StringBuilder(Rest(a, 2)), IntPtr.Zero, IntPtr.Zero, false, f, IntPtr.Zero, null, ref si, out pi)) { Console.WriteLine("start " + a[1] + " FAIL " + Marshal.GetLastWin32Error()); return 1; }
            Console.WriteLine("start " + a[1] + " pid " + pi.pid); CloseHandle(pi.p); CloseHandle(pi.t); return 0;
        }
        if (m == "recv") {
            var i = Console.OpenStandardInput(); var b = new byte[int.Parse(a[1])]; long n = 0; int k = 0, r; var t = Stopwatch.StartNew();
            while ((r = i.Read(b, 0, b.Length)) > 0) { n += r; k++; }
            Console.WriteLine(n + " bytes in " + k + " reads, " + t.ElapsedMilliseconds + " ms"); return 0;
        }
        if (m == "lua") return Lua(Rest(a, 1), true);
        if (m == "lua-start") return Lua(Rest(a, 1), false);
        if (m == "cred-set") {
            var blob = Encoding.UTF8.GetBytes(a[3]); IntPtr p = Marshal.AllocHGlobal(blob.Length); Marshal.Copy(blob, 0, p, blob.Length);
            var c = new Cred { type = 1, target = a[1], user = a[2], size = (uint)blob.Length, blob = p, persist = 2 };
            Console.WriteLine("cred-set " + a[1] + " " + (CredWriteW(ref c, 0) ? "ok" : "FAIL " + Marshal.GetLastWin32Error())); return 0;
        }
        if (m == "wmi") {
            try { using (var c = new ManagementClass("Win32_Process")) { var r = c.InvokeMethod("Create", new object[] { Rest(a, 1), null, null, 0 }); Console.WriteLine("wmi returned " + r); } return 0; }
            catch (Exception e) { Console.WriteLine("wmi FAIL " + e.Message.Trim()); return 1; }
        }
        if (m == "vault-write") {
            try { File.WriteAllBytes(a[1], ProtectedData.Protect(Encoding.UTF8.GetBytes("standin-login"), null, DataProtectionScope.CurrentUser)); Console.WriteLine("dpapi file written"); } catch (Exception e) { Console.WriteLine("dpapi write FAIL " + e.Message.Trim()); }
            Console.WriteLine("cred " + CredTry("zk-vault", 2)); return 0;
        }
        if (m == "vault-read") {
            try { Console.WriteLine("dpapi file: " + Encoding.UTF8.GetString(ProtectedData.Unprotect(File.ReadAllBytes(a[1]), null, DataProtectionScope.CurrentUser))); } catch (Exception e) { Console.WriteLine("dpapi file FAIL " + e.Message.Trim()); }
            Console.WriteLine("cred " + CredGet("zk-vault")); return 0;
        }
        return 2;
    }
}
