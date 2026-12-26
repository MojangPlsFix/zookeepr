import sys; sys.path.insert(0, "tmp-win"); from lib import *
import lib, urllib.request, zipfile, io
B = os.path.abspath("bins"); os.environ["ZK_BINS"] = B
z = zipfile.ZipFile(io.BytesIO(urllib.request.urlopen("https://github.com/MojangPlsFix/zookeepr/releases/download/v0.1.0-alpha.5/zookeepr-0.1.0-alpha.5-windows-x86_64.zip").read()))
for n in z.namelist():
    if ("/conpty/" in n or "/icons/" in n or "/linux/" in n) and not n.endswith("/"):
        d = os.path.join(B, *n.split("/")[1:]); os.makedirs(os.path.dirname(d), exist_ok=True); open(d, "wb").write(z.read(n))
head("state of the machine"); print(os.listdir(B))
ps(CTL, "query user; Get-ItemProperty HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System | Format-List EnableLUA,ConsentPromptBehaviorAdmin,FilterAdministratorToken; Get-MpComputerStatus | Format-List AMRunningMode,RealTimeProtectionEnabled; (Get-CimInstance Win32_OperatingSystem).Caption; Get-NetConnectionProfile | Format-List NetworkCategory")
ps(CTL, "Set-MpPreference -SubmitSamplesConsent 0 -ErrorAction SilentlyContinue; New-Item -ItemType Directory -Force C:\\zk\\conpty\\x64 | Out-Null", show=False)
put(CTL, "tmp-win/ctx.cs", r"C:\zk\ctx.cs")
run(CTL, r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe /nologo /out:C:\zk\ctx.exe /r:System.Management.dll /r:System.Security.dll C:\zk\ctx.cs")
for f in ("zookeepr.exe", "ghostty-vt.dll", "conpty/conpty.dll", "conpty/x64/OpenConsole.exe"): put(CTL, os.path.join(B, f), "C:\\zk\\" + f.replace("/", "\\"))
ps(CTL, "Add-LocalGroupMember -Name 'OpenSSH Users' -Member zkuser,zkfresh -ErrorAction SilentlyContinue")
os.environ["ZK_PW2"] = "admin"
head("the signed-in user of the desktop, over ssh"); run(CTL, r"C:\zk\ctx.exe show")
exec(open("tmp-win/logins.py").read())
exec(open("tmp-win/cores.py").read())
