# Windows PCs and servers over SSH: trial and design

Date: 2026-12-26. For `docs/ROADMAP.md` "Windows PCs as servers". It builds on [`f-ssh.md`](f-ssh.md), which holds for Windows too
where nothing else is said here. No product code: everything below was tried with the core of this branch, unchanged (release
build without LTO), and throwaway scripts; the one piece worth keeping is in the [appendix](#appendix-the-script).

**Targets** (user, 2026-12-26): Windows 11, and the Windows Server versions Microsoft still supports.

How each claim is known: **[run]** tried, **[read]** in source or documentation, **[inferred]** concluded, not tried.

**Tried on**, all through a temporary workflow on GitHub, nothing on the user's PC [run]:

| | Build | What it was good for |
|---|---|---|
| Hosted runners `windows-2025`, `windows-2022`, `windows-11-arm` | 26100, 20348, 26200 (25H2, arm64) | logins, deploy, git, agents, WSL |
| Windows 11 Enterprise, Server 2025, Server 2019 in a virtual machine on a hosted Linux runner (Microsoft's evaluation images) | 26300 (26H2), 26100, 17763 | what a runner cannot show: UAC, a signed-in desktop, sign-out, restart, a public network |

A hosted runner differs from a PC at home: its user is the built-in Administrator without a split token, UAC asks nothing,
Defender's live protection is off on the two servers, somebody is always signed in, and it cannot restart. In the machines UAC and
Defender were as installed. **Results were the same on all of them unless a line says otherwise.**

## Verdict

**It works, with today's core, on Windows 11 and on Server 2019, 2022 and 2025. Joining the core of the app on that PC works at
once, also from an administrator's login. Three things are needed for the rest:**

1. **An administrator's login over SSH is always elevated**, and the core refuses that. With a filtered copy of its token the core
   starts and works, not elevated. [run]
2. **With nobody signed in, programs cannot use logins that Windows keeps** (Credential Manager: git's credential manager, `gh`).
   Claude Code and Codex keep theirs in files and are not affected. [run]
3. **The way the program gets there must be another one.** There is no `sh`, and PowerShell hangs on larger input under `sshd`
   unless it reads it in a certain way. [run]

| Question | Result |
|---|---|
| Core, holder and programs survive the end of the connection | PASS as built: it leaves `sshd`'s job [run] |
| Join the desktop's core over SSH; its terminals are the desktop's | PASS, also elevated [run] |
| Another user of that PC, also an administrator | refused [run] |
| Nobody signed in, just restarted | PASS for a plain user; an administrator needs the filtered token [run] |
| ConPTY, PowerShell, git, Claude Code, Codex with nobody signed in | PASS, but for logins that Windows keeps [run] |
| Install over the one connection, whole or not at all | PASS with the script below [run] |
| Its WSL distros | reachable; their cores end with the connection [run, WSL 1] |

## 1. Which Windows

| Version | Supported until | ConPTY | OpenSSH server | Here |
|---|---|---|---|---|
| Windows 11 | by edition | yes | to install (optional feature) | yes; arm64 runs our x64 program [run] |
| Server 2025 | 2034-11-14 | yes | there, switched off | yes |
| Server 2022 | 2031-10-14 | yes | to install | yes |
| Server 2019 | 2029-01-09 | yes, the first | to install | yes |
| Server 2016 | 2027-01-12 | **no** | not offered | no |

[read: Microsoft's [release list](https://learn.microsoft.com/en-us/windows-server/get-started/windows-server-release-info),
[`CreatePseudoConsole`](https://learn.microsoft.com/en-us/windows/console/createpseudoconsole),
[OpenSSH](https://learn.microsoft.com/en-us/windows-server/administration/openssh/openssh-overview)]

**So one rule: build 17763 or newer.** That lets Windows 10 1809 to 22H2 in at no cost; it was not tried and is not promised.

## 2. What a login over SSH is

### The process

`sshd` runs `<default shell> /c "<command>"` in **session 0**, on a window station of its own, in a job object with
`KILL_ON_JOB_CLOSE` and `BREAKAWAY_OK`. [run; the same in OpenSSH 7.7, 8.1 and 9.5; read in `w32-doexec.c`]

| Started from the login | After the connection ended |
|---|---|
| plain or `DETACHED_PROCESS` | gone |
| `CREATE_BREAKAWAY_FROM_JOB` with `DETACHED_PROCESS` (**ours**) | **alive** |
| breakaway, but on the login's console | alive in three cases, ended in one: never do that |
| WMI `Win32_Process.Create`, administrator | alive, same token and session as the login |
| WMI, plain user | **`Access denied`** |
| Scheduled task, "only when signed in", nobody signed in | never starts |
| Scheduled task without a password (S4U), administrator | alive, and elevated also with `RunLevel Limited` |
| Scheduled task without a password, plain user | `Access denied` |

[run] The core and its PTY holder start with breakaway already, so **they outlive the login as they are**; ten minutes after the
last login a program still ran. Killing `ssh` ends the bridge within 4 s; the terminals stay. [run] **WMI, Herdr's way, is not
needed, and a plain user has no right to it.**

A command that reads nothing stays on that PC after its connection is gone. [run] The bridge reads always.

### The token

| Login | Elevated | Integrity | DPAPI | Credential Manager |
|---|---|---|---|---|
| Plain user, key | no | medium | no (1) | **no**, error 1312 |
| Plain user, password | no | medium | yes | **no** |
| Administrator, key | **yes** | **high** | no (1) | **no** |
| Administrator, password | **yes** | **high** | yes | **no** |
| At the desktop | no | medium | yes | yes |
| Task that keeps the password (administrator only) | yes, can be filtered | high | yes | yes |
| Task without a password (administrator only) | yes | high | no | not what was kept before |

[run] (1) Yes while the same user is signed in at the desktop, and for some time after. All SSH logins are network logons (type 3
with a key, 8 with a password).

- **UAC filters nothing here**: the administrator gets his full rights without a question, and all privileges enabled.
- **A filtered copy** (`CreateRestrictedToken` with `LUA_TOKEN`, medium integrity, the user as owner and in the default DACL)
  needs no privilege. A core started with it is not elevated, starts terminals, outlives the login, and the same user's elevated
  logins reach it. [run on all] Without the default DACL terminals fail with `Access is denied`: an administrator's own objects
  then belong to a group that the filtered token may not use. [run]
- **The built-in Administrator**, whom many servers use, is elevated at the desktop too. Over SSH he behaves like any
  administrator, and the filtered core works for him. [run]

## 3. Joining

The PC's user is an administrator with UAC on, as at most homes. [run on 11, 2025, 2019]

| State of that PC | `core connect` over SSH reaches |
|---|---|
| Signed in, app open or in the tray | **the app's core**: session 1, filtered, with the desktop's logins. New terminals run there, too |
| Signed in, app quit with its core left running | the same core |
| Locked | the same; terminals start as usual |
| Signed in, zookeepr never started, or not installed | no core: a new one (section 4) |
| Signed out | **no core: signing out ends the desktop's core, its holder and all programs.** A new one resumes the tabs |
| Restarted, nobody signed in | no core; `ssh` answers 21 s after the restart, a core starts as `Reboot` and the tabs come back |
| Somebody signs in later, the app starts with him | **the app joins the core that SSH started**, in session 0 |

- **Access**: the socket's DACL names the user, not his rights, so elevated and not elevated is one user. Another plain user gets
  error 10013, another administrator our "not private to this user". [run]
- **`ZOOKEEPR_HOME`**: `sshd` gives a login the user's variables from the registry, as the desktop does [run for `PATH`]. So one
  that is set there leads both to the same instance; the script must not clear it, unlike on Linux. [inferred]
- **What the app there shows**: the tabs opened from outside appear at once. A terminal that the other app took says "This
  terminal was opened in another zookeepr." with **Show it here**. `focus: true` changes the tab there. [run, seen in pictures]
- **The last row is the unpleasant one.** Programs of that core never reach the Credential Manager, also after the sign-in. DPAPI
  works from the sign-in on. [run] Only a core and a holder started at the desktop have it all.
- **Two versions fight** [inferred from `vm/upgrade.rs`]: the app at the desktop restarts an idle core of any *other* build, the
  app over SSH one of an older build. With a newer app outside and an older one at the desktop, each replaces the other's core,
  again and again.

## 4. What works with nobody signed in

| | Key | Password |
|---|---|---|
| Terminals in ConPTY (our `OpenConsole.exe`), PowerShell 5.1 and 7 | yes | yes |
| `PATH` of user and system | yes | yes |
| Claude Code: login in `.credentials.json`, screen | yes | yes |
| Codex: login in `auth.json`, screen (2) | yes | yes |
| git over SSH with a key file | yes [inferred] | yes [inferred] |
| git's credential manager, as it is set up | **no** | **no** |
| the same with `GCM_CREDENTIAL_STORE=dpapi` | no | yes |
| git's `store` helper (a plain file) | yes | yes |
| `gh` with its login in the Credential Manager | **no**, "no oauth token found" | **no** |

[run with stand-in logins: a made-up token in each place, no real account] (2) On the arm64 runner Codex asked for a repair of its
own installation instead.

The documentation of git's credential manager [says the
same](https://github.com/git-ecosystem/git-credential-manager/blob/main/docs/credstores.md) of its default store. An agent that
pushes over `https` therefore fails with nobody signed in. **Way out, for the user to choose**: a key for git, `gh auth login
--insecure-storage`, or signing in there.

**A server that should have everything** needs a scheduled task that keeps the user's password: DPAPI and Credential Manager work
in it, also right after a restart. Only an administrator can make one, and a plain user lacks the right to run it. The filtered
token works there too. [run] It is no part of this design; see the questions.

A key typed over SSH came back after 2 to 12 ms (median; client and server on one machine). [run] Nothing runs after a restart
until somebody connects or signs in, as on Linux.

## 5. Getting there

### Windows or Linux

`ssh -o LogLevel=DEBUG1` prints `remote software version OpenSSH_for_Windows_9.5` **before it signs in** [run: 7.7, 8.1, 9.5]. So
on the first connection the app looks for that line, ends this `ssh` and starts the Windows one: nobody is asked twice, and Linux
servers keep their way unchanged. What it was is kept in the entry. A Windows with another SSH server counts as Linux and gets a
sentence. Today's Linux command on Windows ends in 0.2 s with `'exec' is not recognized`; Git's bash as default shell runs it and
answers `MINGW64_NT`. [run]

### The command

`powershell -NoProfile -NonInteractive -InputFormat None -ExecutionPolicy Bypass -EncodedCommand <starter>`

It has nothing to quote, so every default shell takes it: `cmd`, PowerShell 5.1 and 7, Git's bash. [run] The starter reads the
script from stdin, the script takes the files, checks length and SHA-256, runs `--version`, renames the folder and becomes the
parent of `core connect`.

| Case | Result [run] |
|---|---|
| Missing, then there | `missing`, `installed`, `welcome`; then `ready`, `welcome` |
| One bit flipped; cut after 2 MiB | `damaged`; nothing in place |
| Default shell with a profile that prints | its text comes before the first answer; the marker line skips it |
| Bridge under load: 10 MB up through `core connect` | every part taken, 0.2 to 1.7 s |
| Time to `welcome`, installed, core running | 0.6 to 1.5 s on the runners, 1.5 to 3.3 s in the machines; 0.25 to 0.4 s without PowerShell |
| First time, 16.4 MB on a fast line | 2.1 to 5.3 s |
| Cost while connected | 50 to 75 MB for the waiting PowerShell |

**Traps found** [run]:

- **`sshd` hands over an overlapped pipe.** PowerShell's and .NET's console stream hangs on it for ever once more than some 15 to
  100 KB come. A `FileStream` opened as asynchronous on the same handle reads it whole, every time. Our own bridge and `sftp` have
  no such trouble.
- **`tar.exe` reads the files well but waits for the end of the input**, so it cannot be followed by the bridge on the same
  connection.
- **`&` and quotes in the command** break on Server 2019 with PowerShell as default shell; the encoded command does not.
- **Renaming right after running the new program** failed with `Access is denied` in `cmd` on the arm64 runner, where Defender is
  on. Try again for a moment.
- PowerShell writes `#< CLIXML` and its progress to stderr: `$ProgressPreference` first, and such lines are not shown.

A quicker way for later connections, `cmd /c` with the program's path, exists and was tried; it breaks with spaces in the user's
folder on Server 2019. Start with the one way; take the second when the second of waiting or the memory bothers somebody.

### What goes there

`zookeepr.exe`, `ghostty-vt.dll`, `conpty.dll` and `OpenConsole.exe`, into `%LOCALAPPDATA%\zookeepr\core\<version>-<hash8>\`: the
folder the app's own launcher uses, so an installed zookeepr of the same build is found, not doubled. The Windows app has these
files; the Linux app does not (16 MB, about 7 MB packed [inferred]).

- **SmartScreen** asks about files with a mark of the web; these have none. **Defender** with live protection let the unsigned
  program run. [run]
- **Smart App Control**, which new Windows 11 PCs may have on, can block unsigned programs without a known reputation. [inferred]
  It was in its trial phase in the machine, and nothing was blocked. [run] On a PC where it blocks, the app itself would not run
  either. [inferred]
- **Removal**: `core stop --no-resume --force`, then the folders in `%LOCALAPPDATA%` and `%APPDATA%`: nothing left. [run] With an
  installed app there only our copy goes, as on Linux.

## 6. What the user does once on the other PC

| Step | What can go wrong |
|---|---|
| Install the OpenSSH server (Windows 11, Server 2019 and 2022) | takes long: 4 and 12 minutes on Windows 11, half a minute on the servers [run] |
| Start it, and with Windows | on Server 2025 it is there but off [run] |
| Firewall | on Windows 11 and Server 2025 the rule covers **private networks only**; on a public one the connection times out [run]. Servers often sit in none that is called private |
| Who may sign in | Server 2025 lets in only administrators and the group **OpenSSH Users**; else "Permission denied" as for a wrong key [run] |
| The key | an administrator's goes to `C:\ProgramData\ssh\administrators_authorized_keys`, not into his home. The file must belong to Administrators or SYSTEM. On the runners it belonged to the user who made it, and `sshd` ignored it (`Bad owner`) although Microsoft's own command had set its rights; in the machines it was right [run] |
| Sleep | a sleeping PC does not answer. [inferred; no machine here can sleep] |

**One paste into an administrator's PowerShell installs, starts and adds the key**, and zookeepr can write it, with the user's own
public key in it. With a password instead of a key the last three lines fall away. Two things stay with the user, since they
decide who can reach that PC: setting its network to private (or opening the rule for more), and on Server 2025 putting a user who
is no administrator into OpenSSH Users. Such a user's key goes into his own `.ssh\authorized_keys`.

```powershell
if (!(Get-Service sshd -EA 0)) { Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 }
Set-Service sshd -StartupType Automatic; Start-Service sshd
$k = "$env:ProgramData\ssh\administrators_authorized_keys"
Add-Content $k 'ssh-ed25519 AAAA… me@my-pc'
icacls $k /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F'; icacls $k /setowner '*S-1-5-32-544'
```

[its steps were run one by one, this text as a whole was not]

**What zookeepr can see from outside** and say: no answer (off, asleep, firewall, public network), refused port (server not
started), `OpenSSH_for_Windows` with "Permission denied" (key in the wrong file, group), too old a build. It changes nothing on
that PC by itself. At that PC the app could do the whole paste behind one button and Windows' own question (slice 5).

## 7. Its WSL distros

`ssh pc` and `wsl.exe -d <distro> --exec … core connect` works from a plain user's login, and a distro made over SSH is the one
the desktop sees. [run on Server 2022 and 2025, **WSL 1 only**; WSL 2 cannot run on these runners] The core in the distro ended
with the connection, and with it the terminals; one try with a keeper started outside the job did not change that. [run] It also
needs a third part in the id (`ssh:<key>/wsl:<distro>`) and a rail with two levels.

**Later.** Until then a distro is added like any Linux server, with its own `sshd` and port.

## 8. Design

### The recommended way

1. The app learns from the first line whether it is Windows, and sends the script and what is missing.
2. `core connect` **joins the user's core if one runs**, whoever started it.
3. If none runs, it starts one as today: detached, outside the job. **If the login is elevated, with the filtered token.** A core
   never runs elevated over SSH.
4. Such a core says in `welcome` that it was started by a network login, so the app can say what does not work there.
5. When the user signs in at that PC and his app finds a core of that kind, it offers to move it to the desktop.

One consequence to know: **agents on a Windows server cannot administer it**, although `ssh` alone could. That is what UAC means
at the desktop too.

### What is refused or said, and how

| Case | Text |
|---|---|
| Build below 17763 | "*name* has a Windows that is too old for zookeepr. It needs Windows 11, or Windows Server 2019 or newer." |
| 32-bit | "zookeepr runs on 64-bit Windows only." |
| Not signed in | "*name* did not accept the sign-in. On Windows, an administrator's key belongs in administrators_authorized_keys, and on Server 2025 the user in the group OpenSSH Users." |
| No answer | "*name* does not answer. Check that it is on and awake, that its SSH server runs, and that its network is set to private." |
| The token cannot be filtered | "zookeepr does not run with administrator rights, and could not give them up on *name*. Sign in there as another user, or start zookeepr at that computer." |
| Windows blocks the program | "Windows on *name* does not let zookeepr run: *words*." |
| Nobody signed in (once, dismissible) | "Nobody is signed in on *name*, so programs there cannot use logins that Windows keeps, such as git's or gh's. Claude Code and Codex are not affected." |
| At the PC, a core from outside | "This zookeepr was started over the network and cannot use your saved Windows logins." **Move it here** ("N terminals start again") |

### Security

- **Nothing new listens**, as on Linux: Windows' own `sshd`, opened by the user himself.
- **Who may join**: only the same Windows user, by the socket's DACL and its folder's. Administrators can read everything there
  anyway.
- **An elevated login does not raise the core.** It may join a core with fewer rights; that gives nothing away. The other
  direction is closed: no core with administrator rights, so no terminal or agent of the normal account gets them.
  `ZOOKEEPR_ALLOW_ELEVATED` is never sent. The built-in Administrator is filtered the same way, though his desktop is not: one
  rule.
- **The filter is no wall.** Another program of the same user can ask for rights as it can today; UAC is no security boundary for
  [Microsoft](https://www.microsoft.com/en-us/msrc/windows-security-servicing-criteria) either [read]. It keeps agents from
  changing the system by accident.
- **What a server sends still decides nothing here.** Its paths now look like this PC's own (`C:\…`, `\\host\share`). Every check
  goes by the kind of the environment, never by the look of a path (T1, T2, T10 of `f-ssh.md`); each gets a test with Windows
  paths.
- **The script** runs with `-ExecutionPolicy Bypass`, which only spares the user a question; a company's policy (constrained
  language, AppLocker) still wins. Not tried.
- **No password is kept**, also not in a task.

### Changes per crate

| Crate | What |
|---|---|
| `zookeepr-proto` | `welcome`: a warning code for a core from a network login. `PROTO` stays 2 |
| `zookeepr` | `ipc/platform/windows.rs` (full, so a new file beside it): the filtered token for the detached start. `ipc/launch/detach.rs`: `from_ssh` also on Windows, `SSH_CONNECTION` not passed on. `core/info.rs`: the warning. Moving a core needs no new request: `core stop` that keeps the tabs for the next start is there |
| `zookeepr-app` | new `assets/ssh-connect.ps1`, `ssh-remove.ps1`; `vm/ssh_deploy.rs`, `ssh_deploy.rs`: the first line, several files, the starter; `vm/ssh_end.rs`, `vm/server_words.rs`: texts; `vm/config/servers.rs`: `system = "windows"`, written by the app; `vm/upgrade.rs`: versions; `vm/paste.rs`, `vm/config.rs`: quoting by the shell there |
| `zookeepr-testkit` | nothing new to link; a second user and an administrator for the tests on hosted runners |

### Slices

Each is useful when the ones before it are there.

| # | Slice | Done when | Size |
|---|---|---|---|
| 1 | **Connect.** First line, script, four files, texts, `system` in the entry, build check; by hand and in the add dialog | from the Windows app: a PC with zookeepr running at its desktop is joined, a plain user's login also with nobody there | L |
| 2 | **Administrators.** The filtered start | the same for an administrator after a restart, on Windows 11 and Server | M |
| 3 | **Windows on the other side.** Quoting of pasted text and files, completed paths, project folders, shell setting, removal | paste, upload, add project, remove work as on Linux | M |
| 4 | **One core, two apps.** Versions without a fight; "started over the network"; *Move it here* | the last rows of section 3 behave as the texts say | M |
| 5 | **Setting it up.** The paste with the user's key in the add dialog, better guesses at what is wrong, the button at the other PC | a fresh Windows 11 on a private network is ready with one paste | S to M |
| 6 | **Security review**, `docs/security.md`, checklist for a real PC | review closed | S |
| Later | WSL distros; the Linux app as client; a task with the password for servers | | |

1 and 2 can be built at the same time: one is the app, the other the core. **A release needs 1 to 4 and 6.** Without 4 two
versions fight over one core.

**Built** (2026-12-27): 1 to 6; the checklist for a real PC is in [`release-evidence.md`](../checklists/release-evidence.md). Other than planned: the entry in `config.toml` holds no `system`. The app remembers it while it runs
and `ssh` says it at every connection, so a computer that starts another system gets the right script. After the app's start
the first connection to Windows takes one more `ssh`, which ends before the sign-in; only a jump host that asks for a password asks twice then.

Slice 4 follows the user's decision: joining, not moving. A core of the other kind of login is never replaced by an app, whatever the
versions; where section 8 offers *Move it here*, a banner has the button *Restart it here*, and over SSH only *Got it*. An older
app at the desktop therefore stays with a newer core from outside until that one stops. Slice 5 is two quiet lines in the add dialog of the app for
Windows; the text to paste is `assets/windows-ssh-setup.ps1`.

After the review the script starts nothing but the app's own checked program, and there is no `core\newest` on Windows: the folders' names say
which version is the newest, and `core connect --program <folder>` starts that one's core. **Starting the bridge itself without
administrator rights** from the script was looked at and left: it needs `CreateRestrictedToken` and `CreateProcessAsUser`, which PowerShell reaches
only through a compiled helper in `%TEMP%` (again a folder that anybody of the user's programs can write) or through calls made up in memory, as
malware makes them, which a virus scan may stop [inferred]. It would close little, as PowerShell itself already runs with all rights and
reads the account's settings.

### Tests

- **Pull request**, `windows-2025`: `sshd` is there and running [run]. A script makes a plain user and an administrator with a
  key, as `ci/second-user-socket.ps1` does. Then: install, flipped bit, cut; core and program alive after the end; an
  administrator's core not elevated; join from both logins; another user refused; each default shell. About three minutes
  [inferred from the rounds here].
- **Nightly**: the same on `windows-2022` and `windows-11-arm`.
- **Before a release, by hand or by dispatch**: the virtual machines for UAC, sign-in, sign-out and restart. Ready in 10 minutes
  for a server, 25 for Windows 11 [run]. They need a third-party image (`dockurr/windows`, pinned) and Microsoft's evaluation
  version, so not in every run, and only if the user agrees.
- Unit tests decide what needs no Windows: the first line, answers, texts, versions, quoting.

## 9. Not proven

- A real PC at home: sleep, Wi-Fi, a laptop; two PCs; zookeepr's own app as the client (a script spoke its protocol).
- **Accounts from Microsoft, Entra or a domain**: only local users were tried. The name for `ssh` and a sign-in without any
  password may surprise.
- WSL 2 over SSH. Real logins of agents, `gh` and git. omp, Pi and OpenCode there.
- Smart App Control switched on; other virus scanners; company policies; a home on a network drive.
- Moving a core to the desktop, and the fight of two versions: read, not tried.
- Windows 10; Server Core without a desktop. [the parts used exist there: inferred]

## 10. Questions for the user

1. **Agents on a Windows PC never have administrator rights, also when you sign in as one. Right?** *Recommended: yes*, as at the
   desktop. The alternative is a switch per server, and then every program of yours there can have them.
2. **When you sit down at a PC whose zookeepr was started from outside: may it move to the desktop by itself when nothing runs?**
   *Recommended: yes*, and a button when something does, since its programs start again.
3. **Is it enough that git and `gh` need a login in a file or a key while nobody is signed in?** *Recommended: yes at first.* The
   other way is a task in which Windows keeps your password, for servers.
4. **Do you want to connect from Linux to Windows too?** The Linux app then has to bring or fetch Windows' program (about 7 MB).
   *Recommended: later, fetched from the release at the first need.*
5. **May the app at the other PC get a button that installs and opens Windows' SSH server**, with Windows' question for
   administrator rights? *Recommended: yes, in slice 5.*

## Appendix: the script

As tried on all systems. In front the app writes `$id` (random), `$key` (version and hash) and `$files` (`@(name, bytes, sha256),
…`). To add: the build check, deleting what is left of a failed run, the retry of the rename, `newest` as on Linux.

The starter, `<n>` being the length of the script; it is sent as `-EncodedCommand` (UTF-16LE, base64):

```powershell
$ProgressPreference='SilentlyContinue'
# The console's own stream hangs on sshd's overlapped pipe; an asynchronous FileStream on the same handle does not.
$q=[Console]::OpenStandardInput()
$h=$q.GetType().GetField('_handle',[Reflection.BindingFlags]'NonPublic,Instance').GetValue($q)
$in=New-Object IO.FileStream($h,[IO.FileAccess]::Read,1,$true)
$b=New-Object byte[] <n>;$o=0
while($o -lt <n>){$r=$in.Read($b,$o,<n>-$o);if($r -le 0){exit 9};$o+=$r}
iex([Text.Encoding]::UTF8.GetString($b))
```

The script:

```powershell
$ErrorActionPreference='Stop'
$out=[Console]::OpenStandardOutput()
function Say($t){$b=[Text.Encoding]::ASCII.GetBytes("`n$id $t`n");$out.Write($b,0,$b.Length);$out.Flush()}
$core="$env:LOCALAPPDATA\zookeepr\core";$dir="$core\$key"
if(-not(Test-Path "$dir\zookeepr.exe")){
 $new="$core\.tmp-$id";[void](New-Item -ItemType Directory -Force "$new\conpty\x64");Say 'missing'
 $buf=New-Object byte[] 65536
 foreach($f in $files){$n=[long]$f[1];$h=[Security.Cryptography.SHA256]::Create();$s=[IO.File]::Create("$new\$($f[0])")
  while($n -gt 0){$r=$in.Read($buf,0,[Math]::Min($buf.Length,$n));if($r -le 0){Say 'damaged';exit 1}
   $s.Write($buf,0,$r);[void]$h.TransformBlock($buf,0,$r,$null,0);$n-=$r}
  $s.Close();[void]$h.TransformFinalBlock($buf,0,0)
  if((-join($h.Hash|%{$_.ToString('x2')})) -ne $f[2]){Say 'damaged';exit 1}}
 try{$v=& "$new\zookeepr.exe" --version}catch{Say "cannot-run $_";exit 1}
 Move-Item $new $dir;Say "installed $v"
}else{Say 'ready'}
$p=New-Object Diagnostics.ProcessStartInfo "$dir\zookeepr.exe",'core connect';$p.UseShellExecute=$false
$c=[Diagnostics.Process]::Start($p);$c.WaitForExit();exit $c.ExitCode
```
