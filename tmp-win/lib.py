"""Shared by the rounds: ssh to the Windows under test, from the runner itself (hosted) or from the VM's host."""
import json, os, subprocess, sys, time
WIN = os.name == "nt"
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
os.environ["PYTHONUTF8"] = "1"
T = os.environ.get("RUNNER_TEMP", "/tmp")
KEY = os.path.join(T, "zkkey"); KNOWN = os.path.join(T, "zkknown")
HERE = os.path.dirname(os.path.abspath(__file__))
OUT = sys.argv[1] if len(sys.argv) > 1 else "."
ASK = r"C:\zk\askpass.exe" if WIN else os.path.join(T, "askpass.sh")
HOST, PORT = ("127.0.0.1", "22") if WIN else ("127.0.0.1", "2222")
SSH = os.path.join(os.environ.get("SystemRoot", ""), "System32", "OpenSSH", "ssh.exe") if WIN else "ssh"
CTL = os.environ.get("ZK_CTL", "zkadmin" if WIN else "Docker")
def pw(): return open(os.path.join(T, "zkpw")).read().strip()
def head(t): print(f"\n######## {t}", flush=True)
def args(user, auth="key", extra=()):
    a = [SSH, "-T", "-p", PORT, "-o", "StrictHostKeyChecking=no", "-o", f"UserKnownHostsFile={KNOWN}", "-o", "LogLevel=ERROR", "-o", "ConnectTimeout=10",
         "-o", "ServerAliveInterval=6", "-o", "ServerAliveCountMax=2"]
    a += ["-i", KEY, "-o", "IdentitiesOnly=yes", "-o", "PreferredAuthentications=publickey"] if auth == "key" else ["-o", "PubkeyAuthentication=no", "-o", "PreferredAuthentications=password,keyboard-interactive", "-o", "NumberOfPasswordPrompts=1"]
    return a + list(extra) + ["--", f"{user}@{HOST}"]
def env(auth):
    e = dict(os.environ)
    if auth != "key": e.update(SSH_ASKPASS=ASK, SSH_ASKPASS_REQUIRE="force", ZK_PW=pw(), DISPLAY=":0")
    return e
def run(user, cmd, auth="key", inp=b"", timeout=90, show=True, extra=()):
    t = time.time()
    import tempfile, threading
    with tempfile.TemporaryFile() as fo, tempfile.TemporaryFile() as fe:
        p = subprocess.Popen(args(user, auth, extra) + [cmd], stdin=subprocess.PIPE, stdout=fo, stderr=fe, env=env(auth))
        def feed():
            try: p.stdin.write(inp); p.stdin.close()
            except OSError: pass
        threading.Thread(target=feed, daemon=True).start()
        try: rc = p.wait(timeout)
        except subprocess.TimeoutExpired: p.kill(); p.wait(10); rc = "TIMEOUT"
        fo.seek(0); fe.seek(0); o, e = fo.read(), fe.read()
    if show:
        print(f"--- {user}/{auth}: {cmd if len(cmd) < 300 else cmd[:300] + '…'}\n    rc={rc} in {time.time()-t:.2f}s", flush=True)
        for n, b in (("", o), ("ERR ", e)):
            for l in b.decode("utf-8", "replace").replace("\r", "").split("\n"):
                if l.strip(): print(f"    {n}{l}", flush=True)
    return rc, o, e
def ps(user, script, auth="key", **k):
    """A Windows PowerShell script as -EncodedCommand; its progress goes to stderr as CLIXML, so it is switched off."""
    import base64
    enc = base64.b64encode(("$ProgressPreference='SilentlyContinue';" + script).encode("utf-16-le")).decode()
    show = k.pop("show", True)
    r = run(user, "powershell -NoProfile -NonInteractive -InputFormat None -OutputFormat Text -EncodedCommand " + enc, auth, show=False, **k)
    if show:
        print(f"--- ps as {user}: {script}\n    rc={r[0]}", flush=True)
        for b in r[1:]:
            for l in b.decode("utf-8", "replace").replace("\r", "").split("\n"):
                if l.strip() and not l.startswith("#< CLIXML"): print("    " + l[:900], flush=True)
    return r
WEB = None
def put(user, local, remote, auth="key"):
    """A file into the VM, over http from its host: a large stdin hangs in Windows PowerShell under sshd."""
    global WEB
    import functools, http.server, shutil, threading
    d = os.path.join(T, "web"); os.makedirs(d, exist_ok=True)
    if WEB is None:
        class H(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *a): pass
        WEB = http.server.ThreadingHTTPServer(("0.0.0.0", 8123), functools.partial(H, directory=d)); threading.Thread(target=WEB.serve_forever, daemon=True).start()
    shutil.copy(local, os.path.join(d, "f")); t = time.time()
    r = run(user, f'curl.exe -s -S -m 120 -o "{remote}" http://172.17.0.1:8123/f && for %I in ("{remote}") do @echo %~zI', auth, show=False, timeout=130)
    print(f"put {remote}: {os.path.getsize(local)} bytes, answer {r[1].strip()[-60:]!r} rc {r[0]} in {time.time()-t:.1f}s {r[2][-300:]!r}", flush=True)
PROJ = ["project.add", {"path": "C:\\zk", "folder": True}]
def client(user, stay, reqs, cmd, auth="key", timeout=120, events=False):
    print(f"--- client over ssh as {user}/{auth}: {cmd}", flush=True)
    a = [sys.executable, os.path.join(HERE, "zkclient.py")] + (["--events"] if events else []) + [str(stay), json.dumps(reqs), "--"] + args(user, auth) + [cmd]
    r = subprocess.run(a, capture_output=True, timeout=timeout, env=env(auth))
    print("    " + (r.stdout + r.stderr).decode("utf-8", "replace").replace("\r", "").replace("\n", "\n    "), flush=True)
def procs(names=("ctx.exe", "zookeepr.exe", "OpenConsole.exe", "conhost.exe", "cmd.exe", "powershell.exe", "ping.exe")):
    q = " or ".join(f"name='{n}'" for n in names)
    ps(CTL, f"Get-CimInstance Win32_Process -Filter \"{q}\" | ForEach-Object {{ $o = Invoke-CimMethod -InputObject $_ -MethodName GetOwner; if ($o.User -like 'zk*' -or $_.CommandLine -match 'zookeepr|ctx') {{ '{{0}} pid={{1}} ppid={{2}} s={{3}} {{4}} | {{5}}' -f $o.User, $_.ProcessId, $_.ParentProcessId, $_.SessionId, $_.Name, $_.CommandLine }} }}")
def beats():
    ps(CTL, "Get-Date -Format HH:mm:ss; Get-ChildItem C:\\zk\\out\\*.beat | Sort-Object Name | ForEach-Object { $age=[int]((Get-Date)-$_.LastWriteTime).TotalSeconds; '{0,-46} {1} ({2} s ago)' -f $_.BaseName, $(if ($age -le 3) {'ALIVE'} else {'dead'}), $age }")
def killall(): ps(CTL, "Get-Process ctx,zookeepr -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep 1; Remove-Item C:\\zk\\out\\* -Force -ErrorAction SilentlyContinue", show=False)
