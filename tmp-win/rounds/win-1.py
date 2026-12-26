import os, subprocess, sys, secrets
sys.path.insert(0, "tmp-win"); from lib import *
open(os.path.join(T, "zkpw"), "w").write("Zk!" + secrets.token_hex(12) + "aA1")
subprocess.run([SSH.replace("ssh.exe", "ssh-keygen.exe"), "-q", "-t", "ed25519", "-N", "", "-C", "zkspike", "-f", KEY], check=True)
pub = open(KEY + ".pub").read().strip()
os.environ["PSModulePath"] = ""
e = {k: v for k, v in os.environ.items() if k != "PSModulePath"}
subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", r"tmp-win\setup.ps1", "-Pub", pub, "-Password", pw()], env=e)
import shutil
shutil.copy(r"C:\zk\ctx.exe", ASK)
for f in os.listdir("bins"): shutil.copy(os.path.join("bins", f), r"C:\zk")
exec(open("tmp-win/logins.py").read())
