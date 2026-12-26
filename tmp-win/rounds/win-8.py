import sys; sys.path.insert(0, "tmp-win"); from lib import *
os.makedirs(r"C:\zk\out", exist_ok=True); killall()
ps(CTL, r"Remove-Item C:\Users\zkuser\Documents\WindowsPowerShell -Recurse -Force -ErrorAction SilentlyContinue; Remove-ItemProperty HKLM:\SOFTWARE\OpenSSH -Name DefaultShell -ErrorAction SilentlyContinue", show=False)
exec(open("tmp-win/deploys.py").read())
