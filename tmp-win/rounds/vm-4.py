import sys; sys.path.insert(0, "tmp-win"); from lib import *
exec(open("tmp-win/desktop.py").read())
B = os.path.abspath("bins"); os.environ["ZK_BINS"] = B
put(CTL, "tmp-win/ctx.cs", r"C:\zk\ctx.cs"); killall(); run(CTL, r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe /nologo /out:C:\zk\ctx.exe /r:System.Management.dll /r:System.Security.dll C:\zk\ctx.cs")
IP = subprocess.run(["docker", "inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", "win"], capture_output=True).stdout.decode().strip()
subprocess.run("sudo apt-get install -y -q xvfb freerdp2-x11 >/dev/null 2>&1 || sudo apt-get install -y -q xvfb freerdp3-x11 >/dev/null 2>&1; which xfreerdp xfreerdp3", shell=True)
RDP = None
def rdp(user, password):
    global RDP
    exe = subprocess.run("which xfreerdp || which xfreerdp3", shell=True, capture_output=True).stdout.decode().strip()
    RDP = subprocess.Popen(["xvfb-run", "-a", exe, f"/v:{IP}", f"/u:{user}", f"/p:{password}", "/cert:ignore", "/size:1280x800"], stdout=open(os.path.join(OUT, "rdp.log"), "a"), stderr=subprocess.STDOUT)
    time.sleep(35); run(CTL, "query user")
def beat(name): return [X, "beat", "C:\\zk\\out\\" + name, "9000"]
head("restart, with nobody signing in"); autologon(False); reboot()
ps(CTL, "Get-Process sshd | Format-Table Id,SessionId; Get-CimInstance Win32_Process -Filter \"name='zookeepr.exe' or name='zookeepr-app.exe'\" | Format-Table ProcessId,CommandLine")
head("a plain user, nobody signed in"); client("zkuser", 1, [["terminal.list", {}], ["terminal.new", {}], ["sleep", 6], ["terminal.read", {"id": "$T"}], ["terminal.new", {"argv": beat("plain")}], ["sleep", 5], ["core.status", {}]], Z + " core connect")
ps(CTL, r"Get-Content C:\Users\zkuser\AppData\Local\zookeepr\core.log -ErrorAction SilentlyContinue | Select-String 'started' | Select-Object -Last 3")
head("an administrator, nobody signed in: filtered"); client(CTL, 1, [["terminal.new", {}], ["sleep", 6], ["terminal.read", {"id": "$T"}], ["terminal.new", {"argv": beat("filtered")}], ["sleep", 6], ["core.status", {}]], X + " lua " + I + " core connect")
time.sleep(10); beats(); ps(CTL, rf"Get-Content C:\zk\out\plain,C:\zk\out\filtered | {SHOW}"); procs(("zookeepr.exe", "ctx.exe", "OpenConsole.exe"))
head("the user signs in later (RDP) and opens the app: which core"); rdp(ME, "admin"); desk("ctx2", X + " show"); desk("app", INST + r"\zookeepr-app.exe", 20, out=False); procs(("zookeepr.exe", "zookeepr-app.exe")); shot("app-later"); beats()
head("stand-ins kept at the desktop, read over ssh"); desk("vault", X + r" vault-write C:\zk\out\vault"); run(CTL, X + r" vault-read C:\zk\out\vault"); desk("vault-r", X + r" vault-read C:\zk\out\vault")
client(CTL, 0, [["terminal.new", {"argv": ["cmd", "/c", X + r" vault-read C:\zk\out\vault & ping -n 20 127.0.0.1 >nul"]}], ["sleep", 5], ["terminal.read", {"id": "$T"}]], I + " core connect")
head("the core started at the desktop instead"); ps(CTL, "Get-Process zookeepr-app -ErrorAction SilentlyContinue | Stop-Process -Force", show=False); run(CTL, I + " core stop --force"); time.sleep(2); desk("start", I + " project list")
client(CTL, 0, [["terminal.new", {"argv": ["cmd", "/c", X + r" vault-read C:\zk\out\vault & ping -n 20 127.0.0.1 >nul"]}], ["sleep", 5], ["terminal.read", {"id": "$T"}], ["terminal.new", {"argv": beat("desktop-core")}], ["sleep", 4]], I + " core connect"); procs(("zookeepr.exe", "ctx.exe"))
head("RDP disconnected, not signed out"); RDP.terminate(); time.sleep(8); run(CTL, "query user"); beats(); run(CTL, X + r" vault-read C:\zk\out\vault")
head("signed out"); ps(CTL, "$s=(query user) -match 'Disc|Active' | Select-Object -First 1; if ($s -match '\\s(\\d+)\\s+(Disc|Active)') { logoff $Matches[1] }; Start-Sleep 8; query user"); procs(("zookeepr.exe", "ctx.exe")); beats(); run(CTL, X + r" vault-read C:\zk\out\vault")
ps(CTL, rf"Get-Content C:\Users\{ME}\AppData\Local\zookeepr\core.log | Select-Object -Last 12")
head("the plain user's core after all that"); client("zkuser", 0, [["terminal.list", {}]], Z + " core connect")
exec(open("tmp-win/deploys.py").read())
head("key echo from a Linux client"); client("zkuser", 0, [["terminal.new", {"argv": ["cmd"]}], ["terminal.attach", {"id": "$T", "cols": 80, "rows": 24, "owner": True}], ["sleep", 2], ["echo", 200]], Z + " core connect")
