import sys; sys.path.insert(0, "tmp-win"); from lib import *
os.makedirs(r"C:\zk\out", exist_ok=True)
head("tasks of a plain user without a desktop")
run("zkuser", r'schtasks /create /f /tn zk-np /ru zkuser /np /sc once /st 00:00 /tr "C:\zk\ctx.exe beat C:\zk\out\np 100" & schtasks /run /tn zk-np'); time.sleep(6)
ps(CTL, r"schtasks /query /tn zk-np /v /fo list | Select-String 'Status|Last R|Logon Mode|Run As'; Get-Content C:\zk\out\np -ErrorAction SilentlyContinue | Select-String 'logon|groups|dpapi|cred_l|session|job'")
exec(open("tmp-win/cores.py").read())
