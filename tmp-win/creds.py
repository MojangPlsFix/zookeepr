import lib
Z = r"C:\zk\zookeepr.exe"; X = r"C:\zk\ctx.exe"
CLEAN = {k: v for k, v in os.environ.items() if k != "PSModulePath"}
def local(script, timeout=600):
    r = subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", "$ProgressPreference='SilentlyContinue';" + script], capture_output=True, env=CLEAN, timeout=timeout)
    print("--- local:", script[:200], "\n    " + (r.stdout + r.stderr).decode("utf-8", "replace").replace("\r", "").strip().replace("\n", "\n    ")[-3500:], flush=True)
def desk(name, body):
    """Runs a cmd script as zkuser with an interactive logon (password known, profile loaded), as at the desktop."""
    p = rf"C:\zk\out\{name}.cmd"; open(p, "w", newline="\r\n").write("@echo off\n" + body + "\n")
    local(f"$c=[PSCredential]::new('zkuser',(ConvertTo-SecureString '{pw()}' -AsPlainText -Force)); $p=Start-Process cmd -Credential $c -LoadUserProfile -WorkingDirectory C:\\zk -PassThru -WindowStyle Hidden -ArgumentList '/d /c {p} > C:\\zk\\out\\{name}.txt 2>&1'; [void]$p.WaitForExit(90000); Get-Content C:\\zk\\out\\{name}.txt")
def bat(name, body): open(rf"C:\zk\out\{name}.cmd", "w", newline="\r\n").write("@echo off\n" + body + "\n"); return rf"C:\zk\out\{name}.cmd"
def term(cmd, wait=6, auth="key", first=()):
    client("zkuser", 0, list(first) + [["terminal.new", {"argv": ["cmd", "/d", "/c", cmd + " & ping -n 30 127.0.0.1 >nul"], "cols": 150, "rows": 45}], ["sleep", wait], ["terminal.read", {"id": "$T"}]], Z + " core connect", auth=auth)
NODE = os.path.dirname(shutil.which("node") or r"C:\Program Files\nodejs\node.exe")
head("tools of the agents")
local(f"$env:Path='{NODE};'+$env:Path; npm install -g --prefix C:\\zk\\npm --no-fund --no-audit '@anthropic-ai/claude-code' '@openai/codex' 2>&1 | Select-Object -Last 5; Get-ChildItem C:\\zk\\npm | ForEach-Object Name; icacls C:\\zk\\npm /grant '*S-1-5-32-545:(OI)(CI)RX' /T /Q")
GH = shutil.which("gh") or "gh"; GIT = shutil.which("git") or "git"
print(GH, GIT, NODE)
PATHS = f"set \"PATH=C:\\zk\\npm;{NODE};{os.path.dirname(GH)};{os.path.dirname(GIT)};%PATH%\"\n"
head("what the desktop's user keeps: stand-ins")
os.makedirs(r"C:\zk\repo", exist_ok=True)
STORE = PATHS + rf"""
{X} vault-write C:\zk\out\vault
{X} cred-set gh:github.com:standin standin gho_standin
{X} cred-set gh:github.com: standin gho_standin
mkdir "%APPDATA%\GitHub CLI" 2>nul
(echo github.com:& echo     git_protocol: https& echo     users:& echo         standin:& echo     user: standin) > "%APPDATA%\GitHub CLI\hosts.yml"
git config --global credential.https://git.example.com.provider generic
(echo protocol=https& echo host=git.example.com& echo username=standin& echo password=secret-standin& echo.) | git credential-manager store
mkdir "%USERPROFILE%\.claude" 2>nul
echo {{"claudeAiOauth":{{"accessToken":"sk-ant-oat01-standin","refreshToken":"standin","expiresAt":4102444800000,"scopes":["user:inference","user:profile"],"subscriptionType":"pro"}}}}> "%USERPROFILE%\.claude\.credentials.json"
echo sk-standin-key| codex login --with-api-key
"""
READ = PATHS + rf"""set GCM_INTERACTIVE=never
set GIT_TERMINAL_PROMPT=0
{X} vault-read C:\zk\out\vault
echo [gh] & gh auth token
echo [gcm] & (echo protocol=https& echo host=git.example.com& echo.) | git credential-manager get
echo [codex] & codex login status
echo [claude] & claude auth status
echo [end]
"""
desk("store", STORE); r = bat("read", READ)
head("read back at the desktop"); desk("read0", READ)
for a in ("key", "password"): head("read in a login with " + a); run("zkuser", r, a)
head("read in a task of that login"); run("zkuser", rf'schtasks /create /f /tn zk-read /sc once /st 00:00 /tr "cmd /c {r} > C:\zk\out\task.txt 2>&1" & schtasks /run /tn zk-read'); time.sleep(12); ps(CTL, r"schtasks /query /tn zk-read /v /fo list | Select-String 'Status|Last R|Logon Mode|Run As'; Get-Content C:\zk\out\task.txt")
head("read in a terminal of a core that a key login started"); run("zkuser", Z + " core stop --force", show=False); time.sleep(1); term(r, 14)
head("the same after a password login came to that core"); term(r, 14, "password")
head("a core started by a password login"); run("zkuser", Z + " core stop --force", show=False); time.sleep(1); term(r, 14, "password"); time.sleep(10); head("... and read again once that login has ended"); term(r, 14)
head("a core started at the desktop, its terminal over ssh"); run("zkuser", Z + " core stop --force", show=False); time.sleep(1); desk("core", Z + " project list"); term(r, 14)
head("what is written over ssh with a key, and who can read it")
w = bat("write", PATHS + rf"""set GCM_INTERACTIVE=never
{X} vault-write C:\zk\out\vault2
(echo protocol=https& echo host=git2.example.com& echo username=standin& echo password=x& echo.) | git credential-manager store
echo rc %errorlevel%
set GCM_CREDENTIAL_STORE=dpapi
(echo protocol=https& echo host=git3.example.com& echo username=standin& echo password=x& echo.) | git credential-manager store
echo dpapi rc %errorlevel%
""")
run("zkuser", w); run("zkuser", w, "password"); desk("read2", rf"{X} vault-read C:\zk\out\vault2")
head("the agents draw in ConPTY over ssh (nobody of this user signed in)")
run("zkuser", Z + " core stop --force", show=False); time.sleep(1)
for c in ("claude", "codex"):
    t = bat("run-" + c, PATHS + f"cd /d %USERPROFILE%\n{c} --version\n{c}"); term(t, 14)
run("zkuser", PATHS.replace("\n", "") + " & where claude git powershell pwsh & git --version")
head("shell integration, profile and PATH of a login")
ps("zkuser", r"New-Item -ItemType Directory -Force (Split-Path $PROFILE) | Out-Null; Set-Content $PROFILE 'Write-Output PROFILE-LOADED'; $PROFILE; [Environment]::SetEnvironmentVariable('Path','C:\zk\mine','User'); Get-ExecutionPolicy -List | Out-String")
run("zkuser", "echo %PATH%"); run("zkuser", "powershell -Command 1", ); client("zkuser", 0, [["terminal.new", {"cols": 150, "rows": 30}], ["sleep", 8], ["terminal.read", {"id": "$T"}]], Z + " core connect")
head("a repository of another owner"); run("zkadmin", r"cd /d C:\zk\repo && git init -q && git status -sb"); run("zkuser", r"cd /d C:\zk\repo && git status -sb")
