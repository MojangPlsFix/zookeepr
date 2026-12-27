//! Pure decisions of the Windows PTY (M1.T6, D20): which file a program name runs from (`PATH` + `PATHEXT`), the
//! command line `CreateProcessW` gets (MSVC quoting; `.cmd`/`.bat` through `cmd.exe /d /s /c` with BatBadBut-safe
//! escaping), the environment block and its registry refresh, and which process of a terminal's job counts as its
//! foreground. Command lines are UTF-16 code units and paths plain strings, so this builds and is tested on every
//! OS; `windows.rs` does the IO.
//!
//! Derived from herdr-core crates/herdr-core/src/platform/windows_pty.rs (`resolve`, `batch_line`, `quote`) and
//! windows_foreground.rs (`newest_child`), Apache-2.0; modified. The batch escaping follows Rust std's
//! `make_bat_command_line` (the BatBadBut fix, CVE-2024-24576).

use std::cmp::Ordering;
use std::ffi::OsString;
use std::io;

/// `PATHEXT` when the environment has none.
pub const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

const QUOTE: u16 = b'"' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const SPACE: u16 = b' ' as u16;
const TAB: u16 = b'\t' as u16;
const PERCENT: u16 = b'%' as u16;
const CR: u16 = b'\r' as u16;
const LF: u16 = b'\n' as u16;
const EQUALS: u16 = b'=' as u16;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

/// The file `program` runs from. A name with a directory or drive part is tried as given; a bare name in each
/// `path` directory in order. In one directory the name itself counts only when it has an extension, then each
/// `pathext` extension is appended in order, so npm's extensionless `sh` shim never wins over its `.cmd` twin.
pub fn resolve(program: &str, path: &str, pathext: &str, is_file: impl Fn(&str) -> bool) -> Option<String> {
    let exts: Vec<&str> = pathext
        .split(';')
        .map(str::trim)
        .filter(|ext| !ext.is_empty())
        .collect();
    let find = |base: &str| {
        if has_extension(base) && is_file(base) {
            return Some(base.to_owned());
        }
        exts.iter()
            .map(|ext| format!("{base}{ext}"))
            .find(|candidate| is_file(candidate))
    };
    if program.contains(['\\', '/', ':']) {
        return find(program);
    }
    path.split(';')
        .map(|dir| dir.trim().trim_matches('"'))
        .filter(|dir| !dir.is_empty())
        .find_map(|dir| find(&format!("{}\\{program}", dir.trim_end_matches(['\\', '/']))))
}

/// Whether the last path component has an extension (`a.exe`, not `.profile` or `a.`).
fn has_extension(name: &str) -> bool {
    let file = name.rsplit(['\\', '/']).next().unwrap_or(name);
    file.rfind('.').is_some_and(|dot| dot > 0 && dot + 1 < file.len())
}

/// Whether `file` is a batch file, which only `cmd.exe` runs.
pub fn is_batch(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    lower.ends_with(".cmd") || lower.ends_with(".bat")
}

/// `"program" arg…` as the MSVC runtime and `CommandLineToArgvW` split it back: the program always quoted, an
/// argument quoted when empty or holding a space or tab, backslashes doubled only before a quote.
pub fn command_line(program: &[u16], args: &[Vec<u16>]) -> io::Result<Vec<u16>> {
    if program.contains(&QUOTE) {
        return Err(invalid("a program path cannot contain `\"`"));
    }
    if program.contains(&0) || args.iter().any(|arg| arg.contains(&0)) {
        return Err(invalid("a command line cannot contain NUL"));
    }
    let mut line = Vec::with_capacity(program.len() + 2 + args.iter().map(|arg| arg.len() + 3).sum::<usize>());
    line.push(QUOTE);
    line.extend_from_slice(program);
    line.push(QUOTE);
    for arg in args {
        line.push(SPACE);
        let quote = arg.is_empty() || arg.iter().any(|&unit| unit == SPACE || unit == TAB);
        push_escaped(&mut line, arg, quote, false);
    }
    Ok(line)
}

/// `"<cmd>" /e:ON /v:OFF /d /s /c ""<script>" arg…"`: a batch file run by `cmd.exe` (`cmd` is its absolute path)
/// with no AutoRun (`/d`), no delayed `!` expansion (`/v:OFF`) and the outer quotes stripped (`/s`). Every argument
/// cmd could read as syntax (`& | < > ^ ( )`, quotes, spaces, any other ASCII symbol or a control character) is
/// quoted with its `"` doubled, `%` is defused as `%%cd:~,%` so `%VAR%` never expands, and an argument with a line
/// break is refused (cmd ends the command there).
pub fn batch_line(cmd: &[u16], script: &[u16], args: &[Vec<u16>]) -> io::Result<Vec<u16>> {
    if script.contains(&QUOTE) || script.last() == Some(&BACKSLASH) || cmd.contains(&QUOTE) {
        return Err(invalid("a Windows file name cannot contain `\"` or end with `\\`"));
    }
    if script.contains(&0) || cmd.contains(&0) {
        return Err(invalid("a command line cannot contain NUL"));
    }
    let mut line = Vec::new();
    line.push(QUOTE);
    line.extend_from_slice(cmd);
    line.push(QUOTE);
    line.extend(" /e:ON /v:OFF /d /s /c \"\"".encode_utf16());
    line.extend_from_slice(script);
    line.push(QUOTE);
    for arg in args {
        if arg.iter().any(|&unit| unit == CR || unit == LF || unit == 0) {
            return Err(invalid("a batch file argument cannot contain a line break or NUL"));
        }
        line.push(SPACE);
        let quote = arg.is_empty() || arg.last() == Some(&BACKSLASH) || arg.iter().any(|&unit| bat_unsafe(unit));
        push_escaped(&mut line, arg, quote, true);
    }
    line.push(QUOTE);
    Ok(line)
}

/// Whether cmd could read `unit` as anything but text: every ASCII symbol outside a known-safe set, and controls.
fn bat_unsafe(unit: u16) -> bool {
    let Some(c) = char::from_u32(u32::from(unit)) else {
        return false;
    };
    (c.is_ascii() && !(c.is_ascii_alphanumeric() || r"#$*+-./:?@\_".contains(c))) || c.is_control()
}

/// Appends `arg`, quoted when `quote`: backslashes are doubled only before a quote (and before the closing quote);
/// a `"` is escaped as `\"`, or doubled for cmd (`batch`), where `%` is also defused.
fn push_escaped(line: &mut Vec<u16>, arg: &[u16], quote: bool, batch: bool) {
    if quote {
        line.push(QUOTE);
    }
    let mut backslashes = 0;
    for &unit in arg {
        if unit == BACKSLASH {
            backslashes += 1;
        } else {
            if unit == QUOTE {
                // 2n backslashes before an inner quote, then its escape: `\` for the CRT, a second `"` for cmd.
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
                line.push(if batch { QUOTE } else { BACKSLASH });
            } else if batch && unit == PERCENT {
                // `%cd:~,%` is an empty substring of `%cd%`: the `%` stays, and no `%VAR%` pair can form.
                line.extend("%%cd:~,".encode_utf16());
            }
            backslashes = 0;
        }
        line.push(unit);
    }
    if quote {
        line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
        line.push(QUOTE);
    }
}

/// A command line split the way `CommandLineToArgvW` does (the program up to its closing quote or the first
/// blank; then `2n` backslashes + `"` → `n` and a quote toggle, `2n+1` → `n` and a literal `"`, `""` inside quotes
/// → `"`).
pub fn split(line: &[u16]) -> Vec<String> {
    let mut args = Vec::new();
    let blank = |unit: u16| unit == SPACE || unit == TAB;
    if line.is_empty() {
        return args;
    }
    let mut at = if line[0] == QUOTE {
        let end = line[1..]
            .iter()
            .position(|&unit| unit == QUOTE)
            .map_or(line.len(), |at| at + 1);
        args.push(String::from_utf16_lossy(&line[1..end]));
        end + 1
    } else {
        let end = line.iter().position(|&unit| blank(unit)).unwrap_or(line.len());
        args.push(String::from_utf16_lossy(&line[..end]));
        end
    };
    loop {
        while at < line.len() && blank(line[at]) {
            at += 1;
        }
        if at >= line.len() {
            return args;
        }
        let mut arg = Vec::new();
        let mut quoted = false;
        // Ends at a blank outside quotes or at the end of the line (the `match` below).
        loop {
            let backslashes = line[at..].iter().take_while(|&&unit| unit == BACKSLASH).count();
            at += backslashes;
            if line.get(at) == Some(&QUOTE) {
                arg.extend(std::iter::repeat_n(BACKSLASH, backslashes / 2));
                if backslashes % 2 == 1 {
                    arg.push(QUOTE);
                    at += 1;
                } else if quoted && line.get(at + 1) == Some(&QUOTE) {
                    arg.push(QUOTE);
                    at += 2;
                } else {
                    quoted = !quoted;
                    at += 1;
                }
                continue;
            }
            arg.extend(std::iter::repeat_n(BACKSLASH, backslashes));
            match line.get(at) {
                Some(&unit) if quoted || !blank(unit) => {
                    arg.push(unit);
                    at += 1;
                }
                _ => break,
            }
        }
        args.push(String::from_utf16_lossy(&arg));
    }
}

/// `CreateProcessW`'s `CREATE_UNICODE_ENVIRONMENT` block: `name=value` entries, each NUL-terminated, sorted by
/// name ignoring case, then one more NUL. A name repeated in another case keeps its last value and spelling. A
/// name must be non-empty with `=` at most as its first character (`=C:`), and nothing may hold a NUL.
pub fn env_block(env: &[(Vec<u16>, Vec<u16>)]) -> io::Result<Vec<u16>> {
    for (name, value) in env {
        if name.is_empty() || name[1..].contains(&EQUALS) || name.contains(&0) || value.contains(&0) {
            return Err(invalid("an environment variable name or value is invalid"));
        }
    }
    let mut sorted: Vec<&(Vec<u16>, Vec<u16>)> = env.iter().collect();
    // Stable: among names equal but for case, the original order stays, and the last one wins below.
    sorted.sort_by(|a, b| cmp_folded(&a.0, &b.0));
    let mut block = Vec::new();
    for (at, (name, value)) in sorted.iter().map(|entry| (&entry.0, &entry.1)).enumerate() {
        if sorted
            .get(at + 1)
            .is_some_and(|next| cmp_folded(&next.0, name) == Ordering::Equal)
        {
            continue;
        }
        block.extend_from_slice(name);
        block.push(EQUALS);
        block.extend_from_slice(value);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

/// Orders names as Windows does, ignoring ASCII case.
fn cmp_folded(a: &[u16], b: &[u16]) -> Ordering {
    let fold = |unit: &u16| {
        if (u16::from(b'a')..=u16::from(b'z')).contains(unit) {
            unit - 32
        } else {
            *unit
        }
    };
    a.iter().map(fold).cmp(b.iter().map(fold))
}

/// Where the user's profile is. `CreateEnvironmentBlock` takes these from the logon's profile, not from the
/// registry's environment, so the refresh keeps the daemon's own: a daemon started on another profile (an isolated
/// test home) keeps its terminals' shell history, profile scripts and settings there.
const PROFILE_VARS: [&str; 6] = [
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "HOMEDRIVE",
    "HOMEPATH",
    "HOMESHARE",
];

/// The daemon's environment `base` refreshed with `fresh`, the user and system variables the registry holds now:
/// a fresh value replaces the base one of the same name (any case), and base-only variables (the process's own)
/// stay, as do the [`PROFILE_VARS`] the daemon has.
pub fn refresh_env(
    base: impl IntoIterator<Item = (OsString, OsString)>,
    fresh: Vec<(OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let base: Vec<_> = base.into_iter().collect();
    let kept = |name: &OsString| {
        PROFILE_VARS.iter().any(|var| name.eq_ignore_ascii_case(var))
            && base.iter().any(|(own, _)| own.eq_ignore_ascii_case(name))
    };
    let fresh: Vec<_> = fresh.into_iter().filter(|(name, _)| !kept(name)).collect();
    let mut env: Vec<_> = base
        .into_iter()
        .filter(|(name, _)| !fresh.iter().any(|(new, _)| new.eq_ignore_ascii_case(name)))
        .collect();
    env.extend(fresh);
    env
}

/// One live process of a terminal's job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub parent: u32,
    /// Creation time (FILETIME ticks).
    pub started: u64,
    /// Image file name (`pwsh.exe`).
    pub name: String,
    /// [`is_helper`].
    pub helper: bool,
}

/// Whether the process `(pid, parent id, creation time)` was started by the live process `parent` (pid, creation time). A
/// parent id is only a number: it stays when that parent ends, and Windows gives the number to a later process. So a system
/// process (`csrss`) can name a terminal's shell as its parent, but it is older than the shell.
pub fn is_child((pid, named, created): (u32, u32, u64), parent: (u32, u64)) -> bool {
    named == parent.0 && pid != parent.0 && created >= parent.1
}

/// `root` first, then what it started, out of the processes `named` that give its id as their parent's.
pub fn family(root: ProcInfo, named: impl IntoIterator<Item = ProcInfo>) -> Vec<ProcInfo> {
    let shell = root.born();
    let started = named.into_iter().filter(|proc| proc.is_child_of(shell));
    std::iter::once(root).chain(started).collect()
}

impl ProcInfo {
    /// Which process it is: its pid and creation time.
    fn born(&self) -> (u32, u64) {
        (self.pid, self.started)
    }

    fn is_child_of(&self, parent: (u32, u64)) -> bool {
        is_child((self.pid, self.parent, self.started), parent)
    }
}

/// A pseudo console has no foreground process group. What stands in for one: when the terminal's program `root`
/// is a known shell, the newest live process it started itself (console hosts and helpers aside); otherwise, and while the
/// shell runs nothing, `root`. A program run directly keeps its place when it starts helpers. A process that names
/// `root` as its parent but is older than it was started by an earlier process with the same id.
pub fn in_front(root: u32, procs: &[ProcInfo]) -> u32 {
    started_by(root, procs)
        .max_by_key(|proc| proc.started)
        .map_or(root, |proc| proc.pid)
}

/// The names of what the shell `root` started beside what is [`in_front`], oldest first, without process `known`. A process
/// whose starter has ended (`cmd /c start /b`) is one too: everything of the terminal's job is in `procs`.
pub fn behind(root: u32, procs: &[ProcInfo], known: Option<u32>) -> Vec<String> {
    let front = in_front(root, procs);
    let lives = |child: &ProcInfo| procs.iter().any(|starter| child.is_child_of(starter.born()));
    let left = procs
        .iter()
        .filter(|proc| proc.pid != root && !lives(proc) && !proc.helper && !is_host(&proc.name));
    let mut jobs: Vec<&ProcInfo> = started_by(root, procs)
        .chain(left)
        .filter(|proc| proc.pid != front && Some(proc.pid) != known)
        .collect();
    jobs.sort_by_key(|proc| proc.started);
    jobs.into_iter()
        .map(|proc| program_name(&proc.name).to_owned())
        .collect()
}

fn is_host(name: &str) -> bool {
    ["conhost.exe", "OpenConsole.exe"]
        .iter()
        .any(|host| name.eq_ignore_ascii_case(host))
}

/// What the shell `root` started for its user; nothing for any other program.
fn started_by(root: u32, procs: &[ProcInfo]) -> impl Iterator<Item = &ProcInfo> {
    let is_shell = |name: &str| {
        let name = program_name(name).to_ascii_lowercase();
        matches!(
            name.as_str(),
            "zsh"
                | "bash"
                | "fish"
                | "sh"
                | "dash"
                | "nu"
                | "pwsh"
                | "powershell"
                | "cmd"
                | "elvish"
                | "xonsh"
                | "tcsh"
                | "csh"
                | "ksh"
                | "ion"
        )
    };
    let shell = procs.iter().find(|proc| proc.pid == root && is_shell(&proc.name));
    let born = shell.map(ProcInfo::born);
    procs
        .iter()
        .filter(move |proc| born.is_some_and(|shell| proc.is_child_of(shell)) && !proc.helper && !is_host(&proc.name))
}

/// Whether a program with the standard streams `streams` is a helper that its starter, with `shell`, talks to alone
/// (`oh-my-posh serve` of a PowerShell prompt): all three were given to it (`given`: `STARTF_USESTDHANDLES`) and none is the
/// shell's own. An inherited handle keeps its value.
pub fn is_helper(given: bool, streams: [usize; 3], shell: [usize; 3]) -> bool {
    given && streams.iter().zip(shell).all(|(own, shells)| *own != shells)
}

/// The processes to put back into a terminal's job. A packaged app's children (pwsh from the Store) start outside
/// every job: the desktop app runtime lets them leave even a job that forbids breakaway. `roots` are the job's
/// packaged members and the members adopted earlier ([`keep_adopted`]) (pid, start time), `members` all its pids,
/// `entries` every live process (pid, parent), and `started` a process's start time. A stray (pid, start time) is
/// a non-member whose parent is a root or a stray, started no earlier than that parent (an older one is the child
/// of an earlier process with the same id). A program that left the job on purpose (a core started in the
/// terminal) has a parent that is neither and stays out.
pub fn strays(
    roots: &[(u32, u64)],
    members: &[u32],
    entries: &[(u32, u32)],
    mut started: impl FnMut(u32) -> Option<u64>,
) -> Vec<(u32, u64)> {
    let mut parents: Vec<(u32, u64)> = roots.to_vec();
    let mut out = Vec::new();
    let mut seen: Vec<u32> = members.to_vec();
    let mut grew = true;
    while grew {
        grew = false;
        for &(pid, parent) in entries {
            if seen.contains(&pid) {
                continue;
            }
            let Some(&starter) = parents.iter().find(|(p, _)| *p == parent) else {
                continue;
            };
            seen.push(pid);
            if let Some(at) = started(pid).filter(|at| is_child((pid, parent, *at), starter)) {
                parents.push((pid, at));
                out.push((pid, at));
                grew = true;
            }
        }
    }
    out
}

/// Drops from `adopted` (pid, start time of what the warden put into a job) the processes no longer in the job:
/// gone, or their pid now another process's (a different start time). The rest stay roots of [`strays`], so a
/// child a stray started before it joined is adopted on a later round.
pub fn keep_adopted(adopted: &mut Vec<(u32, u64)>, members: &[u32], mut started: impl FnMut(u32) -> Option<u64>) {
    adopted.retain(|&(pid, at)| members.contains(&pid) && started(pid) == Some(at));
}

/// The terminals the adoption warden looks after ([`strays`]): only those whose program is packaged, so the
/// warden runs only while one of them lives and never wakes otherwise.
pub struct Warden<T> {
    watched: Vec<T>,
    running: bool,
}

impl<T> Warden<T> {
    pub const fn new() -> Warden<T> {
        Warden {
            watched: Vec::new(),
            running: false,
        }
    }

    /// Adds a terminal if its program is `packaged`; `true` when the warden must start.
    pub fn watch(&mut self, terminal: T, packaged: bool) -> bool {
        if !packaged {
            return false;
        }
        self.watched.push(terminal);
        !std::mem::replace(&mut self.running, true)
    }

    /// One round: drops the terminals that are gone (`live` gives `None`) and returns the others, or `None` when
    /// none is left and the warden must stop.
    pub fn round<U>(&mut self, live: impl Fn(&T) -> Option<U>) -> Option<Vec<U>> {
        let mut out = Vec::new();
        self.watched.retain(|terminal| match live(terminal) {
            Some(terminal) => {
                out.push(terminal);
                true
            }
            None => false,
        });
        if out.is_empty() {
            self.running = false;
            return None;
        }
        Some(out)
    }
}

impl<T> Default for Warden<T> {
    fn default() -> Warden<T> {
        Warden::new()
    }
}

/// The short program name of an image path: its file name without a `.exe` suffix (`C:\x\pwsh.exe` → `pwsh`).
pub fn program_name(image: &str) -> &str {
    let file = image.rsplit(['\\', '/']).next().unwrap_or(image);
    match file.len().checked_sub(4) {
        Some(stem) if file.get(stem..).is_some_and(|ext| ext.eq_ignore_ascii_case(".exe")) => &file[..stem],
        _ => file,
    }
}

/// A process's current directory as its parameters hold it (`C:\work\`): without the trailing backslash, except
/// for a drive root (`C:\`).
pub fn trim_cwd(dir: &str) -> &str {
    match dir.strip_suffix('\\') {
        Some(rest) if !rest.is_empty() && !rest.ends_with(':') => rest,
        _ => dir,
    }
}

#[cfg(test)]
#[path = "win_plan_tests.rs"]
mod tests;
