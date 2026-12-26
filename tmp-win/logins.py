head("what the runner itself is")
if WIN: print(subprocess.run([r"C:\zk\ctx.exe", "show"], capture_output=True).stdout.decode("utf-8", "replace"))
X = r"C:\zk\ctx.exe"; O = "C:\\zk\\out\\"
USERS = [("zkuser", "key"), ("zkuser", "password"), ("zkadmin", "key"), ("zkadmin", "password")]
for u, a in USERS:
    head(f"login {u} with {a}"); run(u, X + " show", a)
head("whoami /priv"); run("zkadmin", "whoami /priv"); run("zkuser", "whoami /priv")
head("what a login starts, and what is left of it")
for u, a in USERS:
    n = f"{u}-{a}"
    for how in ("inherit", "detached", "breakaway", "breakaway-detached"):
        run(u, f"{X} start {how} {X} beat {O}{n}-{how} 400", a, show=False)
    run(u, f"{X} wmi {X} beat {O}{n}-wmi 400", a)
    run(u, f'schtasks /create /f /tn zk-{n} /sc once /st 00:00 /tr "{X} beat {O}{n}-task 400" & schtasks /run /tn zk-{n}', a)
    ps(u, f"$a=New-ScheduledTaskAction -Execute '{X}' -Argument 'beat {O}{n}-task-s4u 400'; $p=New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType S4U; try {{ Register-ScheduledTask zk-{n}-s4u -Action $a -Principal $p -Force -ErrorAction Stop | Out-Null; Start-ScheduledTask zk-{n}-s4u -ErrorAction Stop; 's4u task started' }} catch {{ 'S4U FAIL ' + $_ }}", a)
time.sleep(8); beats()
ps(CTL, "Get-ChildItem C:\\zk\\out -Exclude *.beat | Sort-Object Name | ForEach-Object { '== ' + $_.Name; Get-Content $_ | Select-String -Pattern ' (user|session|elevated|elevation_type|groups|logon|integrity|job|station|parent|dpapi|cred_local|cred_enterprise|cred_session)=' | ForEach-Object { $_.Line } }")
killall()
