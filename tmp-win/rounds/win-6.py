import sys; sys.path.insert(0, "tmp-win"); from lib import *
import shutil, zipfile, io, urllib.request
z = zipfile.ZipFile(io.BytesIO(urllib.request.urlopen("https://github.com/MojangPlsFix/zookeepr/releases/download/v0.1.0-alpha.5/zookeepr-0.1.0-alpha.5-windows-x86_64.zip").read()))
for n in z.namelist():
    if "/linux/" in n and not n.endswith("/"):
        os.makedirs(r"C:\zk\linux", exist_ok=True); open(r"C:\zk\linux\zookeepr", "wb").write(z.read(n))
os.makedirs(r"C:\zk\out", exist_ok=True); killall()
ps(CTL, "Get-Process powershell -ErrorAction SilentlyContinue | Where-Object Id -ne $PID | Stop-Process -Force -ErrorAction SilentlyContinue; Remove-ItemProperty HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell -ErrorAction SilentlyContinue", show=False)
subprocess.run([os.path.join(os.environ["windir"], r"Microsoft.NET\Framework64\v4.0.30319\csc.exe"), "/nologo", r"/out:C:\zk\ctx.exe", "/r:System.Management.dll", "/r:System.Security.dll", r"tmp-win\ctx.cs"])
exec(open("tmp-win/recv.py").read())
exec(open("tmp-win/creds.py").read())
exec(open("tmp-win/wsl.py").read())
