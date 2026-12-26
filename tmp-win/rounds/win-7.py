import sys; sys.path.insert(0, "tmp-win"); from lib import *
import shutil
os.makedirs(r"C:\zk\out", exist_ok=True); killall()
src = open("tmp-win/creds.py").read(); exec(src[:src.index('head("tools of the agents")')])
NODE = r"C:\Program Files\nodejs"; GIT = r"C:\Program Files\Git\cmd"; U = r"C:\Program Files\Git\usr\bin"
PATHS = f"set \"PATH=C:\\zk\\npm;{NODE};{GIT};{U};%PATH%\"\nset GCM_INTERACTIVE=never\nset GIT_TERMINAL_PROMPT=0\n"
desk("gcm-store", PATHS + r"""printf "protocol=https\nhost=git.example.com\nusername=standin\npassword=secret-standin\n\n" | git -c credential.helper=manager credential approve
echo rc %errorlevel%
""")
G = bat("gcm-get", PATHS + r"""printf "protocol=https\nhost=git.example.com\n\n" | git -c credential.helper= -c credential.helper=manager credential fill
echo [store a new one]
printf "protocol=https\nhost=git4.example.com\nusername=standin\npassword=x\n\n" | git -c credential.helper= -c credential.helper=manager credential approve
printf "protocol=https\nhost=git4.example.com\n\n" | git -c credential.helper= -c credential.helper=manager credential fill
set GCM_CREDENTIAL_STORE=dpapi
echo [dpapi store]
printf "protocol=https\nhost=git5.example.com\nusername=standin\npassword=x\n\n" | git -c credential.helper= -c credential.helper=manager credential approve
printf "protocol=https\nhost=git5.example.com\n\n" | git -c credential.helper= -c credential.helper=manager credential fill
echo [plain file: helper store]
printf "protocol=https\nhost=git6.example.com\nusername=standin\npassword=x\n\n" | git -c credential.helper= -c credential.helper=store credential approve
printf "protocol=https\nhost=git6.example.com\n\n" | git -c credential.helper= -c credential.helper=store credential fill
""")
desk("gcm-desk", "call " + G)
for a in ("key", "password"): head("git's credential manager, login with " + a); run("zkuser", G, a)
head("the agents' own state over ssh with a key")
run("zkuser", bat("status", PATHS + "call claude --version\ncall claude auth status\ncall codex login status\n"))
head("the agents draw in ConPTY, nobody signed in")
for c in ("claude", "codex"):
    t = bat("run-" + c, PATHS + f"cd /d %USERPROFILE%\ncall {c}")
    client("zkuser", 0, [["terminal.new", {"argv": ["cmd", "/d", "/c", t], "cols": 110, "rows": 32}], ["sleep", 16], ["terminal.read", {"id": "$T"}]], Z + " core connect")
head("omp and pi"); run("zkuser", "where omp pi opencode")
exec(open("tmp-win/deploys.py").read())
head("WSL's core with a keeper that left the login's job")
w = r'"C:\Program Files\WSL\wsl.exe"'
run("zkuser", rf"{X} start breakaway-detached {w} -d zk --exec /root/z core keepalive"); time.sleep(3)
client("zkuser", 1, [["terminal.new", {"argv": ["sleep", "500"]}], ["sleep", 2]], rf"{w} -d zk --exec /root/z core connect"); 
run("zkuser", rf"{X} start breakaway-detached {w} -d zk --exec /root/z core keepalive")
time.sleep(15); run("zkuser", rf"{w} -d zk -- ps -o pid,args", timeout=60); client("zkuser", 0, [["terminal.list", {}]], rf"{w} -d zk --exec /root/z core connect")
