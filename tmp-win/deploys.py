import lib, deploy
Z = r"C:\zk\zookeepr.exe"; X = r"C:\zk\ctx.exe"
head("versions of ssh and what it prints about the other side")
r = subprocess.run([a if a != "LogLevel=ERROR" else "LogLevel=DEBUG1" for a in lib.args("zkuser")] + ["ver"], capture_output=True); print("\n".join(l for l in r.stderr.decode("utf-8", "replace").replace("\r", "").split("\n") if "remote software" in l or "Authenticated" in l or "Authenticating" in l or "Sending command" in l or "Authenticated" in l))
head("the Linux command on Windows")
run("zkuser", """exec /bin/sh -c 't=$(head -c 5; echo .); test "$(printf %s "${t%.}" | cksum)" = "1 5" || { echo "no" >&2; exit 1; }; eval "${t%.}"' zookeepr-connect""", inp=b"hello")
head("deploy")
run("zkuser", Z + " core stop --force"); ps("zkuser", "Remove-Item -Recurse -Force $env:LOCALAPPDATA\\zookeepr", show=False)
SRC = r"C:\zk" if WIN else os.environ["ZK_BINS"]
deploy.go(lib, "zkuser", "key", SRC, flip=True); deploy.go(lib, "zkuser", "key", SRC, cut=2 << 20)
ps("zkuser", "Get-ChildItem -Recurse $env:LOCALAPPDATA\\zookeepr -Force | ForEach-Object FullName")
deploy.go(lib, "zkuser", "key", SRC); deploy.go(lib, "zkuser", "key", SRC); deploy.go(lib, "zkuser", "key", SRC, usefast=True)
def shell(p):
    ps(CTL, f"New-ItemProperty HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell -Value '{p}' -Force | Out-Null" if p else "Remove-ItemProperty HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell", show=False)
for s in (r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", r"C:\Program Files\PowerShell\7\pwsh.exe", r"C:\Program Files\Git\bin\bash.exe"):
    if not b"True" in ps(CTL, f"Test-Path '{s}'", show=False)[1]: print("not here:", s); continue
    head("default shell " + s); shell(s)
    deploy.go(lib, "zkuser", "key", SRC); deploy.go(lib, "zkuser", "key", SRC, usefast=True); deploy.go(lib, "zkuser", "key", SRC, usefast=True, key="spike-0000000" + str(len(s) % 7 + 2))
    run("zkuser", "exec /bin/sh -c 'echo hi' x")
shell(None)
procs()
head("clean removal")
run("zkuser", r"cmd /d /c C:\zk\zookeepr.exe core stop --no-resume --force"); time.sleep(1)
ps("zkuser", "Remove-Item -Recurse -Force $env:LOCALAPPDATA\\zookeepr; Test-Path $env:LOCALAPPDATA\\zookeepr"); procs()
killall()
