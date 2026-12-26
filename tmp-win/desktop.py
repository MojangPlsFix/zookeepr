import lib, deploy
Z = r"C:\zk\zookeepr.exe"; X = r"C:\zk\ctx.exe"; ME = CTL
INST = rf"C:\Users\{ME}\AppData\Local\Programs\zookeepr"; I = INST + r"\zookeepr.exe"
SHOW = "Select-String 'user=|session|elev|admin_|groups|logon|integrity|job|dpapi|cred_l|station'"
def desk(name, line, wait=6, level="Limited", out=True):
    """Runs a command line in the desktop session of the signed-in user (an interactive task)."""
    body = f"@echo off\r\n{line} > C:\\zk\\out\\{name}.txt 2>&1\r\n" if out else f"@echo off\r\nstart \"\" {line}\r\n"
    ps(CTL, f"Set-Content C:\\zk\\out\\{name}.cmd @'\n{body}\n'@; $a=New-ScheduledTaskAction -Execute cmd -Argument '/d /c C:\\zk\\out\\{name}.cmd' -WorkingDirectory C:\\zk; $p=New-ScheduledTaskPrincipal -UserId {ME} -LogonType Interactive -RunLevel {level}; Register-ScheduledTask zd-{name} -Action $a -Principal $p -Force | Out-Null; Start-ScheduledTask zd-{name}; Start-Sleep {wait}; Get-Content C:\\zk\\out\\{name}.txt -ErrorAction SilentlyContinue; 'task result ' + (Get-ScheduledTaskInfo zd-{name}).LastTaskResult", timeout=wait + 60, show=False) if not out else (print("--- desk:", line), print("    " + ps(CTL, f"Set-Content C:\\zk\\out\\{name}.cmd @'\n{body}\n'@; $a=New-ScheduledTaskAction -Execute cmd -Argument '/d /c C:\\zk\\out\\{name}.cmd' -WorkingDirectory C:\\zk; $p=New-ScheduledTaskPrincipal -UserId {ME} -LogonType Interactive -RunLevel {level}; Register-ScheduledTask zd-{name} -Action $a -Principal $p -Force | Out-Null; Start-ScheduledTask zd-{name}; Start-Sleep {wait}; Get-Content C:\\zk\\out\\{name}.txt -ErrorAction SilentlyContinue; 'task result ' + (Get-ScheduledTaskInfo zd-{name}).LastTaskResult", timeout=wait + 60, show=False)[1].decode("utf-8", "replace").replace("\r", "").replace("\n", "\n    "), flush=True))
def shot(name):
    open(os.path.join(OUT, "shot.ps1"), "w").write("Add-Type -AssemblyName System.Windows.Forms,System.Drawing;$b=[Windows.Forms.SystemInformation]::VirtualScreen;$i=New-Object Drawing.Bitmap $b.Width,$b.Height;$g=[Drawing.Graphics]::FromImage($i);$g.CopyFromScreen($b.Location,[Drawing.Point]::Empty,$b.Size);$i.Save('C:\\zk\\out\\s.png')")
    put(CTL, os.path.join(OUT, "shot.ps1"), r"C:\zk\out\shot.ps1"); ps(CTL, "Remove-Item C:\\zk\\out\\s.png -ErrorAction SilentlyContinue", show=False)
    desk("shot", r"powershell -NoProfile -ExecutionPolicy Bypass -File C:\zk\out\shot.ps1", 7)
    import base64
    b = ps(CTL, "[Convert]::ToBase64String([IO.File]::ReadAllBytes('C:\\zk\\out\\s.png'))", show=False)[1].decode().strip()
    if b: open(os.path.join(OUT, name + ".png"), "wb").write(base64.b64decode(b))
def reboot(wait_user=False):
    t = time.time(); run(CTL, "shutdown /r /t 0"); time.sleep(20)
    while time.time() - t < 400:
        if run(CTL, "ver", show=False, timeout=15)[0] == 0: break
        time.sleep(2)
    print(f"ssh answers {time.time()-t:.0f} s after the restart was asked for", flush=True); run(CTL, "query user")
def autologon(on): ps(CTL, f"$k='HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon'; Set-ItemProperty $k AutoAdminLogon '{int(on)}'; Remove-ItemProperty $k AutoLogonCount -ErrorAction SilentlyContinue", show=False)
def logoff(): ps(CTL, "$s=(query user) -match 'Active' | Select-Object -First 1; if ($s -match '\\s(\\d+)\\s+Active') { logoff $Matches[1]; 'signed out session ' + $Matches[1] }; Start-Sleep 5; query user")
