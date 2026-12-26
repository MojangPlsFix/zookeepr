import sys; sys.path.insert(0, "tmp-win"); from lib import *
os.makedirs(r"C:\zk\out", exist_ok=True); killall()
ps(CTL, r"Remove-ItemProperty HKLM:\SOFTWARE\OpenSSH -Name DefaultShell -ErrorAction SilentlyContinue", show=False)
exec(open("tmp-win/cores.py").read())
