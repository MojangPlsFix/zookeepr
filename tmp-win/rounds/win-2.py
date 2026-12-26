import sys; sys.path.insert(0, "tmp-win"); from lib import *
import lib, urllib.request, zipfile, io, shutil
subprocess.run([os.path.join(os.environ["windir"], r"Microsoft.NET\Framework64\v4.0.30319\csc.exe"), "/nologo", r"/out:C:\zk\ctx.exe", "/r:System.Management.dll", "/r:System.Security.dll", r"tmp-win\ctx.cs"])
shutil.copy(r"C:\zk\ctx.exe", ASK)
z = zipfile.ZipFile(io.BytesIO(urllib.request.urlopen("https://github.com/MojangPlsFix/zookeepr/releases/download/v0.1.0-alpha.5/zookeepr-0.1.0-alpha.5-windows-x86_64.zip").read()))
for n in z.namelist():
    if "/conpty/" in n and not n.endswith("/"):
        d = os.path.join(r"C:\zk", *n.split("/")[1:]); os.makedirs(os.path.dirname(d), exist_ok=True); open(d, "wb").write(z.read(n))
head("why administrators' keys were refused")
print(subprocess.run(["powershell", "-NoProfile", "-Command", r"""
$f='C:\ProgramData\ssh\administrators_authorized_keys'; (Get-Acl $f).Owner; icacls $f
Select-String -Path C:\ProgramData\ssh\logs\sshd.log -Pattern 'administrators_authorized|owner|permission|AllowGroups|not allowed|Failed password|S4U|Logon' | Select-Object -Last 14 | ForEach-Object Line
icacls $f /setowner '*S-1-5-32-544'; (Get-Acl $f).Owner
Add-LocalGroupMember -Name 'OpenSSH Users' -Member zkuser,zkfresh -ErrorAction SilentlyContinue; Get-LocalGroup *ssh* | Out-String
Clear-Content C:\ProgramData\ssh\logs\sshd.log -ErrorAction SilentlyContinue
"""], capture_output=True, env={k: v for k, v in os.environ.items() if k != "PSModulePath"}).stdout.decode("utf-8", "replace"))
run("zkadmin", "whoami"); run("zkadmin", "whoami", "password"); run("zkuser", "whoami", "password")
print("\n".join(open(r"C:\ProgramData\ssh\logs\sshd.log", errors="replace").read().splitlines()[-400:]) if "zkadmin" not in run("zkadmin", "whoami", show=False)[1].decode() else "log not needed")
exec(open("tmp-win/logins.py").read())
exec(open("tmp-win/cores.py").read())
