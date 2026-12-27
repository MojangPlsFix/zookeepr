//! What counts as a job of a shell and what outlives it, over a written `/proc`.

use std::path::PathBuf;

use super::*;

/// Its processes; the shell is 10 on pts/7, started by the holder 9.
struct Table(PathBuf);

const TTY: [&str; 3] = ["/dev/pts/7"; 3];
const FILES: [&str; 3] = ["/dev/null", "LOG", "LOG"];

impl Table {
    fn new(name: &str) -> Table {
        let table = Table(std::env::temp_dir().join(format!("zk-pty-{name}-{}", std::process::id())));
        fs::create_dir_all(&table.0).unwrap();
        fs::write(table.0.join("log"), "").unwrap();
        table.add(9, "zookeepr", [1, 9, 9], ["pipe:[1]"; 3]);
        table.add(10, "zsh", [9, 10, 10], TTY);
        table
    }

    /// `ids`: its parent, group and session. `LOG` stands for a regular file, "" for a closed stream.
    fn add(&self, pid: u32, name: &str, ids: [u32; 3], streams: [&str; 3]) {
        self.front(pid, name, ids, streams, 10);
    }

    fn front(&self, pid: u32, name: &str, [parent, group, session]: [u32; 3], streams: [&str; 3], front: u32) {
        let dir = self.0.join(pid.to_string());
        fs::create_dir_all(dir.join("fd")).unwrap();
        let rest = "0 ".repeat(13);
        let state = if name == "ended" { "Z" } else { "S" };
        let stat = format!("{pid} ({name}) {state} {parent} {group} {session} 34823 {front} {rest}77 0\n");
        fs::write(dir.join("stat"), stat).unwrap();
        for (fd, file) in streams.iter().enumerate().filter(|(_, file)| !file.is_empty()) {
            let file = if *file == "LOG" {
                self.0.join("log")
            } else {
                file.into()
            };
            let fd = dir.join("fd").join(fd.to_string());
            let _ = fs::remove_file(&fd);
            std::os::unix::fs::symlink(file, fd).unwrap();
        }
    }

    fn write(&self, pid: u32, file: &str, text: &str) {
        fs::write(self.0.join(pid.to_string()).join(file), text).unwrap();
    }

    fn jobs(&self, known: Option<u32>) -> Vec<String> {
        jobs_of(Shell { pid: 10, known }, &self.0, &Processes::default())
    }

    fn detached(&self, units: &[u32]) -> Vec<String> {
        let shell = Shell { pid: 10, known: None };
        detached(&[shell], &[9], units, &self.0, &Processes::default())
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const NONE: [&str; 0] = [];

#[test]
fn jobs_are_the_other_groups_that_no_program_talks_to() {
    let table = Table::new("jobs");
    table.front(10, "zsh", [9, 10, 10], TTY, 60);
    table.add(11, "oh-my-posh", [10, 10, 10], TTY);
    // Node calls its process `node-MainThread`; omp gives itself a name.
    table.add(33, "node-MainThread", [10, 33, 10], TTY);
    table.write(33, "cmdline", "node\0/w/server.js\0");
    table.add(34, "node-MainThread", [10, 34, 10], TTY);
    table.write(34, "cmdline", "node\0--watch\0");
    table.add(35, "omp", [10, 35, 10], TTY);
    table.write(35, "cmdline", "/home/u/.bun/bin/bun\0/x/dist/cli.js\0");
    // A redirected job may read what it starts.
    table.add(36, "make", [32, 32, 10], ["pipe:[3]", "pipe:[3]", "LOG"]);
    // A pipeline is one job, by the name of its leader.
    table.add(19, "tee", [10, 20, 10], TTY);
    table.add(20, "npm (dev) x", [10, 20, 10], ["", "pipe:[1]", ""]);
    table.add(31, "quiet", [10, 31, 10], ["/dev/tty", "LOG", "LOG"]);
    // `server </dev/null >log 2>&1 &` ends with its shell too.
    table.add(32, "server", [10, 32, 10], FILES);
    table.add(40, "ended", [10, 40, 10], TTY);
    // gitstatus of Powerlevel10k, as it runs beside every prompt.
    table.add(50, "zsh", [10, 50, 10], ["", "/dev/null", "/dev/null"]);
    table.add(51, "gitstatusd", [50, 50, 10], ["/dev/null", "pipe:[2]", "/dev/null"]);
    // An agent in front of them.
    table.add(60, "claude", [10, 60, 10], TTY);
    let rest = ["quiet", "server", "server.js", "node", "omp"];
    assert_eq!(table.jobs(None), [&["npm (dev) x"][..], &rest].concat());
    assert_eq!(table.jobs(Some(19)), rest, "the group of a known program");
    let units = [9, 10, 11, 19, 20, 31, 32, 33, 34, 35, 36, 50, 51, 60];
    assert_eq!(table.detached(&units), NONE, "all of it ends with the tab");
}

/// `sudo` in the background: its streams are root's to read, so it counts.
#[test]
fn a_job_whose_streams_cannot_be_read_counts() {
    use std::os::unix::fs::PermissionsExt;
    let table = Table::new("sudo");
    table.add(20, "sudo", [10, 20, 10], ["pipe:[1]"; 3]);
    assert_eq!(table.jobs(None), NONE);
    let fds = table.0.join("20/fd");
    fs::set_permissions(&fds, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads everything.
    let counted = !rustix::process::geteuid().is_root();
    assert_eq!(!table.jobs(None).is_empty(), counted);
    fs::set_permissions(&fds, fs::Permissions::from_mode(0o700)).unwrap();
}

/// What a closed tab leaves running ends with the holder's unit: named there, and not as a job.
#[test]
fn what_outlives_its_tab_is_detached() {
    let table = Table::new("detached");
    let ignores_hangup = "Name:\tx\nSigIgn:\t0000000000001001\n";
    // `nohup train &`, and one that kept the terminal.
    for (pid, name, streams) in [(20, "train", FILES), (21, "loud", TTY)] {
        table.add(pid, name, [10, pid, 10], streams);
        table.write(pid, "status", ignores_hangup);
    }
    // `(server </dev/null >log 2>&1 &)`: no job of the shell.
    table.add(22, "server", [1, 22, 10], FILES);
    // A tmux server, with a shell in it and what that runs.
    table.add(30, "tmux: server", [1, 30, 30], ["/dev/null"; 3]);
    table.add(31, "zsh", [30, 31, 31], ["/dev/pts/9"; 3]);
    table.add(32, "vim", [31, 32, 31], ["/dev/pts/9"; 3]);
    // `nohup python3 train.py >log 2>&1 &`, which reads a child through a pipe, and `nohup sh -c 'a | b' >log`.
    table.add(23, "python3", [10, 23, 10], FILES);
    table.write(23, "status", ignores_hangup);
    table.write(23, "cmdline", "python3\0train.py\0");
    table.add(24, "gzip", [23, 23, 10], ["/dev/null", "pipe:[4]", "LOG"]);
    table.write(24, "status", ignores_hangup);
    table.add(25, "sh", [10, 25, 10], FILES);
    table.write(25, "status", ignores_hangup);
    table.add(26, "sleep", [25, 25, 10], ["/dev/null", "pipe:[5]", "/dev/null"]);
    table.add(27, "cat", [25, 25, 10], ["pipe:[5]", "LOG", "/dev/null"]);
    table.write(26, "status", ignores_hangup);
    table.write(27, "status", ignores_hangup);
    // Scripts by their name; one of a tab that is closed, in the session of its shell.
    table.add(33, "node-MainThread", [1, 33, 33], FILES);
    table.write(33, "cmdline", "/usr/bin/node\0/w/bin/astro.mjs\0preview\0");
    table.add(34, "python3", [1, 34, 800], FILES);
    table.write(34, "cmdline", "python3\0-m\0http.server\0");
    // `bun run dev`: `run` is no script.
    table.add(35, "bun", [1, 35, 35], FILES);
    table.write(35, "cmdline", "/home/u/.bun/bin/bun\0run\0dev\0");
    let mut units = vec![9, 10];
    units.extend(20..=35);
    let want = [
        "train",
        "loud",
        "server",
        "train.py",
        "sh",
        "tmux",
        "astro.mjs",
        "python3",
        "bun",
    ];
    let sorted = |mut names: Vec<String>| {
        names.sort();
        names
    };
    let want = sorted(want.map(str::to_owned).to_vec());
    assert_eq!(sorted(table.detached(&units)), want);
    assert_eq!(table.jobs(None), NONE);

    // Nobody's loss: agents of the login, a harness's daemon, a Windows program, what an agent's tab or a program in the
    // shell started, and another unit's processes.
    for (pid, name) in [
        (40, "ssh-agent"),
        (41, "omp daemon"),
        (42, "notepad.exe"),
        (43, "gitstatusd-linu"),
    ] {
        table.add(pid, name, [1, pid, pid], ["/dev/null"; 3]);
        units.push(pid);
    }
    // Nor what starts again by itself, by its command; one of them is still in the shell's session.
    let commands = [
        (
            44,
            "git",
            "/usr/libexec/git-core/git\0credential-cache--daemon\0/home/u/s\0",
        ),
        (
            45,
            "java",
            "/usr/bin/java\0-Xmx512m\0org.gradle.launcher.daemon.bootstrap.GradleDaemon\09\0",
        ),
        (46, "ssh", "ssh: /home/u/.ssh/cm-host [mux]\0"),
        // A Windows program started from WSL, by its relay: the name is cut before `.exe`.
        (
            48,
            "VeryLongWindows",
            "/init\0/mnt/c/Program Files/x/VeryLongWindowsTool.exe\0VeryLongWindowsTool.exe\0",
        ),
        (
            47,
            "dotnet",
            "/usr/bin/dotnet\0/sdk/MSBuild.dll\0/nologo\0/nodemode:1\0",
        ),
    ];
    for (pid, name, line) in commands {
        let session = if pid == 44 { 10 } else { pid };
        table.add(pid, name, [1, pid, session], ["/dev/null"; 3]);
        table.write(pid, "cmdline", line);
        units.push(pid);
    }
    table.add(50, "claude", [9, 50, 50], TTY);
    table.add(51, "mcp", [50, 51, 51], FILES);
    table.add(52, "left", [1, 52, 50], FILES);
    table.add(60, "firefox", [1, 60, 60], FILES);
    units.extend([50, 51, 52]);
    assert_eq!(sorted(table.detached(&units)), want);

    // Without a unit of the holder nothing but the terminals ends.
    assert_eq!(table.detached(&[]), NONE);
}

/// What hears the hangup ends with its tab, so the tab is asked about, although the rest of the job goes on: `nohup ./run.sh &`
/// with a Node in it, and `nohup a | b >log &`, where `nohup` is for the first alone.
#[test]
fn a_job_lasts_only_when_all_of_it_does() {
    let table = Table::new("partly");
    let (ignores, hears) = ("SigIgn:\t0000000000000001\n", "SigIgn:\t0000000000000000\n");
    for (pid, name, ids, status) in [
        (20, "run.sh", [10, 20, 10], ignores),
        (21, "node", [20, 20, 10], hears),
        (30, "a", [10, 30, 10], ignores),
        (31, "b", [10, 30, 10], hears),
    ] {
        table.add(pid, name, ids, TTY);
        table.write(pid, "status", status);
    }
    // A suspended client of tmux: its sessions live in the server.
    table.add(40, "tmux: client", [10, 40, 10], TTY);
    table.write(40, "status", hears);
    assert_eq!(table.jobs(None), ["run.sh", "a"]);
    assert_eq!(table.detached(&[9, 10, 20, 21, 30, 31, 40]), NONE);
}

#[test]
fn a_script_is_named_only_where_its_runtime_runs_it() {
    let table = Table::new("names");
    for (n, (name, line, want)) in [
        ("node", "node server.js", "server.js"),
        ("node-MainThread", "/usr/bin/node /w/server.js", "server.js"),
        ("node22", "node22 ./a.mjs", "a.mjs"),
        ("bun", "bun dev.ts", "dev.ts"),
        ("bun", "bun run dev", "bun"),
        ("deno", "deno run main.ts", "deno"),
        ("python", "python train.py", "train.py"),
        ("python3", "python3 -m http.server", "python3"),
        ("python3.12", "/usr/bin/python3.12 /w/train.py", "train.py"),
        ("ruby3.2", "ruby3.2 app.rb", "app.rb"),
        ("perl", "perl x.pl", "x.pl"),
        // Names that begin like one.
        ("bunzip2", "bunzip2 dump.sql.bz2", "bunzip2"),
        ("nodemon", "nodemon app.js", "nodemon"),
        ("node_exporter", "node_exporter ./x", "node_exporter"),
        ("pythonw", "pythonw a.py", "pythonw"),
        ("python3-config", "python3-config ./x", "python3-config"),
        ("rubocop", "rubocop a.rb", "rubocop"),
        ("perldoc", "perldoc a.pl", "perldoc"),
        ("denoise", "denoise a.wav", "denoise"),
        // Others, and one that named itself.
        ("javac", "javac Main.java", "javac"),
        ("java", "java -jar app.jar", "java"),
        ("vim", "vim notes.txt", "vim"),
        ("omp", "/home/u/.bun/bin/bun /x/dist/cli.js", "omp"),
        ("npm run dev", "npm run dev", "npm run dev"),
        ("sleep", "", "sleep"),
    ]
    .into_iter()
    .enumerate()
    {
        let pid = 100 + u32::try_from(n).unwrap();
        table.add(pid, name, [10, pid, 10], TTY);
        table.write(pid, "cmdline", &line.replace(' ', "\0"));
        assert_eq!(table.jobs(None), [want], "{line}");
        fs::remove_dir_all(table.0.join(pid.to_string())).unwrap();
    }
}
