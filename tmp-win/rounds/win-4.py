import sys; sys.path.insert(0, "tmp-win"); from lib import *
os.makedirs(r"C:\zk\out", exist_ok=True); killall()
ps(CTL, r"Remove-ItemProperty HKLM:\SOFTWARE\OpenSSH -Name DefaultShell -ErrorAction SilentlyContinue", show=False)
head("how a Windows PowerShell takes stdin")
for f in ("", "-InputFormat None "):
    import base64
    c = base64.b64encode("$i=[Console]::OpenStandardInput();$b=New-Object byte[] 65536;$n=0;$k=0;while(($r=$i.Read($b,0,65536)) -gt 0){$n+=$r;$k++};\"$n in $k reads\"".encode("utf-16-le")).decode()
    run("zkuser", f"powershell -NoProfile -NonInteractive {f}-EncodedCommand {c}", inp=os.urandom(12 << 20), timeout=60)
exec(open("tmp-win/cores.py").read())
