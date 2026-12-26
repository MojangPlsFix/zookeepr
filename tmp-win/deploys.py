import lib, deploy2
Z = r"C:\zk\zookeepr.exe"; X = r"C:\zk\ctx.exe"
SRC = r"C:\zk" if WIN else os.environ["ZK_BINS"]; TAR = deploy2.archive(SRC); print("tar", len(TAR))
WIPE = r"$c=Get-ChildItem $env:LOCALAPPDATA\zookeepr\core -Filter spike* -ErrorAction SilentlyContinue; $c | Remove-Item -Recurse -Force"
head("versions of ssh and what it prints about the other side")
r = subprocess.run([a if a != "LogLevel=ERROR" else "LogLevel=DEBUG1" for a in lib.args("zkuser")] + ["ver"], capture_output=True); print("\n".join(l for l in r.stderr.decode("utf-8", "replace").replace("\r", "").split("\n") if "remote software" in l or "Authenticated" in l or "Authenticating" in l))
head("deploy with cmd and tar"); run("zkuser", Z + " core stop --force", show=False); ps("zkuser", WIPE, show=False)
deploy2.go(lib, "zkuser", "key", TAR, cut=2 << 20); ps("zkuser", r"Get-ChildItem $env:LOCALAPPDATA\zookeepr\core -Force | ForEach-Object Name")
deploy2.go(lib, "zkuser", "key", TAR); 
for _ in range(3): deploy2.go(lib, "zkuser", "key", TAR)
import deploy
head("deploy with PowerShell reading an overlapped pipe"); 
for _ in range(2): deploy.go(lib, "zkuser", "key", SRC, key="spike-ps01", flip=True)
deploy.go(lib, "zkuser", "key", SRC, key="spike-ps01", cut=2 << 20)
for _ in range(4): deploy.go(lib, "zkuser", "key", SRC, key="spike-ps01")
for k in ("spike-ps02", "spike-ps03", "spike-ps04"): deploy.go(lib, "zkuser", "key", SRC, key=k)
deploy.go(lib, "zkadmin", "key", SRC, key="spike-ps01")
ps("zkuser", r"Get-ChildItem $env:LOCALAPPDATA\zookeepr\core -Force | ForEach-Object Name")
q = subprocess.Popen(lib.args("zkuser") + [deploy.starter(5)], stdin=-1, stdout=-1, stderr=-1); time.sleep(4)
ps(CTL, "Get-Process powershell | Format-Table Name,Id,@{n='MB';e={[math]::Round($_.WorkingSet64/1MB,1)}},@{n='PrivMB';e={[math]::Round($_.PrivateMemorySize64/1MB,1)}}"); q.kill()
def shell(p): ps(CTL, f"New-ItemProperty HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell -Value '{p}' -Force | Out-Null" if p else "Remove-ItemProperty HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell", show=False)
for s in (r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", r"C:\Program Files\PowerShell\7\pwsh.exe", r"C:\Program Files\Git\bin\bash.exe"):
    if b"True" not in ps(CTL, f"Test-Path '{s}'", show=False)[1]: print("not here:", s); continue
    head("default shell " + s); shell(s); k = "spike-1000000" + str(len(s) % 7)
    for _ in range(2): deploy2.go(lib, "zkuser", "key", TAR, key=k, bash="bash" in s); deploy.go(lib, "zkuser", "key", SRC, key="spike-ps1" + str(len(s) % 7))
    run("zkuser", "exec /bin/sh -c 'uname -s -m; echo hi' x"); run("zkuser", "ver")
ps(CTL, "Remove-ItemProperty HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell", show=False); shell(None)
head("memory of a connection"); q = subprocess.Popen(lib.args("zkuser") + [deploy2.command("spike-00000001", "x" * 16)], stdin=-1, stdout=-1, stderr=-1); time.sleep(3)
ps(CTL, "Get-Process cmd,zookeepr,conhost,sshd* | Sort-Object Name | Format-Table Name,Id,SessionId,@{n='MB';e={[math]::Round($_.WorkingSet64/1MB,1)}},@{n='PrivMB';e={[math]::Round($_.PrivateMemorySize64/1MB,1)}}"); q.kill()
head("Defender on what was copied"); ps(CTL, "Get-MpComputerStatus | Format-List RealTimeProtectionEnabled; Get-MpThreatDetection | Select-Object -First 5 | Format-List; Get-AuthenticodeSignature C:\\zk\\zookeepr.exe | Format-List Status; Get-Item C:\\Users\\zkuser\\AppData\\Local\\zookeepr\\core\\spike-00000001\\zookeepr.exe -Stream * -ErrorAction SilentlyContinue | Format-Table Stream")
head("clean removal"); run("zkuser", Z + " core stop --no-resume --force"); time.sleep(1); ps("zkuser", r"Remove-Item -Recurse -Force $env:LOCALAPPDATA\zookeepr, $env:APPDATA\zookeepr -ErrorAction SilentlyContinue; Test-Path $env:LOCALAPPDATA\zookeepr"); procs(("zookeepr.exe", "OpenConsole.exe"))
