//! AC-BUD-01 on the release processes (`just perf-budget`): what each process holds armed, read from `/proc` (on
//! Linux directly, in the WSL distro through `wsl.exe`). A thread blocked with a deadline (a timed futex,
//! `epoll_wait` with a timeout, a sleep) holds a timer, and so does an armed `timerfd`: calloop and `polling`, GPUI's
//! timer thread among them, put their deadline on a timerfd and block in `epoll_wait` without a timeout, which the
//! thread's `syscall` line cannot show.

use std::time::Duration;

use super::*;

/// What a thread's `/proc/<pid>/task/<tid>/syscall` line says about its wait (x86-64 syscall numbers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wait {
    /// On a CPU or between system calls.
    Running,
    /// Blocked with no deadline (or in a call that cannot carry one), by system call number.
    Untimed(u64),
    /// Blocked until a deadline: an armed timer, by system call name.
    Timed(&'static str),
}

/// The system call number and hex arguments of a `syscall` line: `running`, `-1 sp pc`, or `nr arg0 … arg5 sp pc`.
fn call_of(line: &str) -> Option<(u64, Vec<u64>)> {
    let mut parts = line.split_whitespace();
    let nr = parts.next()?.parse::<u64>().ok()?;
    let args = parts
        .take(6)
        .map(|a| u64::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or(0))
        .collect();
    Some((nr, args))
}

/// Classifies one `syscall` line.
pub(super) fn wait_of(line: &str) -> Wait {
    let Some((nr, args)) = call_of(line) else {
        return Wait::Running;
    };
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    // A millisecond timeout argument is a C `int`: the low 32 bits, -1 for none.
    let ms = |i: usize| arg(i) as u32 as i32;
    let timed = match nr {
        // futex: FUTEX_WAIT, _LOCK_PI, _WAIT_BITSET, _WAIT_REQUEUE_PI, _LOCK_PI2 with a timeout pointer.
        202 => matches!(arg(1) & 0x7f, 0 | 6 | 9 | 11 | 13) && arg(3) != 0,
        // futex_waitv, ppoll, epoll_pwait2, select, pselect6, rt_sigtimedwait: a timeout pointer.
        449 | 441 => arg(3) != 0,
        271 | 128 => arg(2) != 0,
        23 | 270 => arg(4) != 0,
        7 => ms(2) > 0,
        232 | 281 => ms(3) > 0,
        35 | 230 => true,
        _ => false,
    };
    let name = match nr {
        202 => "futex",
        449 => "futex_waitv",
        441 => "epoll_pwait2",
        271 => "ppoll",
        128 => "rt_sigtimedwait",
        23 => "select",
        270 => "pselect6",
        7 => "poll",
        232 => "epoll_wait",
        281 => "epoll_pwait",
        _ => "nanosleep",
    };
    if timed { Wait::Timed(name) } else { Wait::Untimed(nr) }
}

/// The epoll instance a thread is blocked on: the first argument of `epoll_wait`, `epoll_pwait` or `epoll_pwait2`.
fn epoll_of(line: &str) -> Option<u64> {
    call_of(line)
        .filter(|(nr, _)| matches!(nr, 232 | 281 | 441))
        .and_then(|(_, args)| args.first().copied())
}

/// `(seconds, nanoseconds)` as fdinfo prints a time.
fn time_of(text: &str) -> Option<Duration> {
    let (s, ns) = text.trim().strip_prefix('(')?.strip_suffix(')')?.split_once(',')?;
    Some(Duration::new(s.trim().parse().ok()?, ns.trim().parse().ok()?))
}

/// A timerfd's `it_value` (left until it fires; zero while disarmed) and `it_interval`, from its
/// `/proc/<pid>/fdinfo/<fd>` text; `None` for any other fd.
pub(super) fn timerfd(fdinfo: &str) -> Option<(Duration, Duration)> {
    let field = |key: &str| fdinfo.lines().find_map(|l| l.strip_prefix(key)).and_then(time_of);
    if !fdinfo.lines().any(|l| l.starts_with("clockid:")) {
        return None;
    }
    Some((field("it_value:")?, field("it_interval:")?))
}

/// The fds an epoll instance watches: the `tfd:` lines of its fdinfo.
pub(super) fn epoll_watches(fdinfo: &str) -> Vec<u64> {
    fdinfo
        .lines()
        .filter_map(|l| {
            l.trim_start()
                .strip_prefix("tfd:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
        .collect()
}

/// One look at a process: `(thread name, syscall line)` of every thread, `(fd, fdinfo text)` of its timerfds and
/// epoll instances.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Look {
    pub threads: Vec<(String, String)>,
    pub fds: Vec<(u64, String)>,
}

/// Whether a `/proc/<pid>/fd/<fd>` link names a timerfd or an epoll instance: the fds a [`Look`] reads.
pub(super) fn watched_link(link: &str) -> bool {
    link.contains("[timerfd]") || link.contains("[eventpoll]")
}

/// A timerfd found armed in some looks.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Armed {
    pub fd: u64,
    /// The threads blocked on an epoll instance that watches it, sorted.
    pub waiters: Vec<String>,
    /// Left until it fires, per look that found it armed, in look order.
    pub left: Vec<Duration>,
    pub interval: Duration,
}

/// The Agents ages' minute tick (M3.U1), the one timer a focused window keeps.
const TICK: Duration = Duration::from_secs(60);

impl Armed {
    /// One one-shot deadline at most a minute away, counting down, re-armed at most once to a full minute between
    /// two looks (the tick fired and waits for the next): the minute tick, as far as `/proc` tells.
    fn is_minute_tick(&self) -> bool {
        let rises: Vec<Duration> = self.left.windows(2).filter(|w| w[1] > w[0]).map(|w| w[1]).collect();
        self.interval.is_zero()
            && self.left.iter().all(|&l| l <= TICK)
            && rises.len() <= 1
            && rises.iter().all(|&r| r + Duration::from_secs(1) >= TICK)
    }

    fn describe(&self) -> String {
        let left = self.left.first().map_or(0.0, Duration::as_secs_f64);
        let repeat = if self.interval.is_zero() {
            "one-shot".to_owned()
        } else {
            format!("every {:.1} s", self.interval.as_secs_f64())
        };
        let who = if self.waiters.is_empty() {
            "no thread waits on it".to_owned()
        } else {
            format!("waited on by {}", self.waiters.join(", "))
        };
        format!("fd {} ({who}), {left:.1} s left, {repeat}", self.fd)
    }
}

/// What one process holds over its looks.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Timers {
    /// `thread (system call)` of each thread caught in a timed wait, sorted and deduplicated.
    pub timed: Vec<String>,
    /// Every timerfd found armed, by fd.
    pub armed: Vec<Armed>,
    /// The most threads one look saw.
    pub threads: usize,
}

/// What a process may hold while idle (PLAN §Performance budgets): nothing, or in a focused window the minute tick
/// (M5.U2: "only the focused 60 s tick").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Allowed {
    Nothing,
    MinuteTick,
}

impl Timers {
    /// What `looks` of one process show.
    pub fn of(looks: &[Look]) -> Timers {
        let mut timed: Vec<String> = looks
            .iter()
            .flat_map(|l| &l.threads)
            .filter_map(|(name, line)| match wait_of(line) {
                Wait::Timed(call) => Some(format!("{name} ({call})")),
                _ => None,
            })
            .collect();
        timed.sort();
        timed.dedup();
        let mut armed: Vec<Armed> = Vec::new();
        for look in looks {
            for (fd, info) in &look.fds {
                let Some((left, interval)) = timerfd(info).filter(|(left, _)| !left.is_zero()) else {
                    continue;
                };
                let waiters = look
                    .fds
                    .iter()
                    .filter(|(_, info)| epoll_watches(info).contains(fd))
                    .flat_map(|(epoll, _)| {
                        look.threads
                            .iter()
                            .filter(move |(_, line)| epoll_of(line) == Some(*epoll))
                            .map(|(name, _)| name.clone())
                    });
                match armed.iter_mut().find(|a| a.fd == *fd) {
                    Some(a) => {
                        a.waiters.extend(waiters);
                        a.left.push(left);
                        a.interval = a.interval.max(interval);
                    }
                    None => armed.push(Armed {
                        fd: *fd,
                        waiters: waiters.collect(),
                        left: vec![left],
                        interval,
                    }),
                }
            }
        }
        for a in &mut armed {
            a.waiters.sort();
            a.waiters.dedup();
        }
        armed.sort_by_key(|a| a.fd);
        let threads = looks.iter().map(|l| l.threads.len()).max().unwrap_or(0);
        Timers { timed, armed, threads }
    }

    /// Whether the process holds no more than `allowed`.
    pub fn within(&self, allowed: Allowed) -> bool {
        self.timed.is_empty()
            && match allowed {
                Allowed::Nothing => self.armed.is_empty(),
                Allowed::MinuteTick => self.armed.len() <= 1 && self.armed.iter().all(Armed::is_minute_tick),
            }
    }
}

/// The AC-BUD-01 row of one process: what it holds, against what it may hold.
pub(super) fn timer_row(label: &str, t: &Timers, allowed: Allowed, note: &str) -> Row {
    let waits = if t.timed.is_empty() {
        format!("0 of {} threads in a timed wait", t.threads)
    } else {
        format!(
            "{} of {} threads in a timed wait: {}",
            t.timed.len(),
            t.threads,
            t.timed.join(", ")
        )
    };
    let fds = if t.armed.is_empty() {
        "no armed timerfd".to_owned()
    } else {
        let each: Vec<String> = t.armed.iter().map(Armed::describe).collect();
        format!("{} armed timerfd: {}", t.armed.len(), each.join("; "))
    };
    let budget = match allowed {
        Allowed::Nothing => "0",
        Allowed::MinuteTick => "only the focused 60 s tick",
    };
    row(
        &format!("{label}: timers armed while idle (AC-BUD-01)"),
        budget,
        format!("{waits}; {fds}"),
        gate(t.within(allowed)),
        note,
    )
}

/// A `/bin/sh` script printing `looks` looks 100 ms apart at each of `pids`: per thread `T <look> <pid>\t<comm>\t<syscall>`,
/// per timerfd or epoll fd `F <look> <pid>\t<fd>\t<fdinfo, lines joined with ;>`. [`parse_looks`] reads it.
pub(super) fn look_script(pids: &[u32], looks: usize) -> String {
    let list: Vec<String> = pids.iter().map(u32::to_string).collect();
    format!(
        "i=1; while [ $i -le {looks} ]; do for p in {pids}; do \
         for t in /proc/$p/task/*; do printf 'T %s %s\\t%s\\t%s\\n' $i $p \"$(cat $t/comm)\" \"$(cat $t/syscall)\"; done; \
         for f in /proc/$p/fd/*; do case $(readlink $f) in *'[timerfd]'*|*'[eventpoll]'*) \
         printf 'F %s %s\\t%s\\t%s\\n' $i $p ${{f##*/}} \"$(tr '\\n' ';' < /proc/$p/fdinfo/${{f##*/}})\";; esac; done; \
         done; [ $i -lt {looks} ] && sleep 0.1; i=$((i+1)); done 2>/dev/null; true",
        pids = list.join(" ")
    )
}

/// The looks of [`look_script`]'s output: per pid of `pids`, `looks` looks in order.
pub(super) fn parse_looks(out: &str, pids: &[u32], looks: usize) -> Vec<Vec<Look>> {
    let mut all = vec![vec![Look::default(); looks]; pids.len()];
    for line in out.lines() {
        let f: Vec<&str> = line.splitn(3, '\t').collect();
        let [head, a, b] = f[..] else { continue };
        let mut h = head.split(' ');
        let (Some(kind), Some(Ok(i)), Some(Ok(pid))) = (
            h.next(),
            h.next().map(str::parse::<usize>),
            h.next().map(str::parse::<u32>),
        ) else {
            continue;
        };
        let (Some(p), Some(look)) = (
            pids.iter().position(|&x| x == pid),
            i.checked_sub(1).filter(|&i| i < looks),
        ) else {
            continue;
        };
        let look = &mut all[p][look];
        match (kind, a.parse::<u64>()) {
            ("T", _) => look.threads.push((a.to_owned(), b.to_owned())),
            ("F", Ok(fd)) => look.fds.push((fd, b.replace(';', "\n"))),
            _ => {}
        }
    }
    all
}

#[test]
fn syscall_lines_classify_timed_and_untimed_waits() {
    let line = |nr: u64, args: [u64; 6]| {
        let a: Vec<String> = args.iter().map(|a| format!("{a:#x}")).collect();
        format!("{nr} {} 0x7ffc 0x7f00", a.join(" "))
    };
    assert_eq!(wait_of("running"), Wait::Running);
    assert_eq!(wait_of("-1 0x7ffc 0x7f00"), Wait::Running);
    // futex: FUTEX_WAIT_BITSET|PRIVATE without and with a timeout; FUTEX_WAIT|PRIVATE|CLOCK_REALTIME timed;
    // FUTEX_WAKE never waits.
    assert_eq!(
        wait_of(&line(202, [1, 0x89, 0, 0, 0, u64::from(u32::MAX)])),
        Wait::Untimed(202)
    );
    assert_eq!(wait_of(&line(202, [1, 0x89, 0, 0x7ff0, 0, 0])), Wait::Timed("futex"));
    assert_eq!(wait_of(&line(202, [1, 0x180, 0, 0x7ff0, 0, 0])), Wait::Timed("futex"));
    for op in [6, 11, 13] {
        assert_eq!(
            wait_of(&line(202, [1, op, 0, 0x7ff0, 0, 0])),
            Wait::Timed("futex"),
            "op {op}"
        );
    }
    assert_eq!(wait_of(&line(202, [1, 0x81, 1, 0x7ff0, 0, 0])), Wait::Untimed(202));
    // Millisecond timeouts: -1 (none, as 32 or 64 bits) and 0 (no wait) are untimed.
    for nr in [232, 281] {
        assert_eq!(wait_of(&line(nr, [3, 0x7ff0, 8, u64::MAX, 0, 0])), Wait::Untimed(nr));
        assert_eq!(wait_of(&line(nr, [3, 0x7ff0, 8, 0xffff_ffff, 0, 0])), Wait::Untimed(nr));
        assert_eq!(wait_of(&line(nr, [3, 0x7ff0, 8, 0, 0, 0])), Wait::Untimed(nr));
        assert!(matches!(wait_of(&line(nr, [3, 0x7ff0, 8, 16, 0, 0])), Wait::Timed(_)));
    }
    assert_eq!(wait_of(&line(7, [0x7ff0, 2, u64::MAX, 0, 0, 0])), Wait::Untimed(7));
    assert_eq!(wait_of(&line(7, [0x7ff0, 2, 0, 0, 0, 0])), Wait::Untimed(7));
    assert_eq!(wait_of(&line(7, [0x7ff0, 2, 100, 0, 0, 0])), Wait::Timed("poll"));
    // Timeout pointers, each at its own argument.
    for (nr, at, name) in [
        (449, 3, "futex_waitv"),
        (441, 3, "epoll_pwait2"),
        (271, 2, "ppoll"),
        (128, 2, "rt_sigtimedwait"),
        (23, 4, "select"),
        (270, 4, "pselect6"),
    ] {
        let mut args = [9u64; 6];
        args[at] = 0;
        assert_eq!(wait_of(&line(nr, args)), Wait::Untimed(nr), "{name} without a timeout");
        args[at] = 0x7ff0;
        assert_eq!(wait_of(&line(nr, args)), Wait::Timed(name));
    }
    assert_eq!(wait_of(&line(35, [0x7ff0, 0, 0, 0, 0, 0])), Wait::Timed("nanosleep"));
    assert_eq!(wait_of(&line(230, [0; 6])), Wait::Timed("nanosleep"));
    assert_eq!(wait_of(&line(0, [3, 0x7ff0, 65536, 0, 0, 0])), Wait::Untimed(0));
}

/// fdinfo texts as Linux 6.x prints them.
#[cfg(test)]
mod fdinfo {
    pub fn timerfd(value: (u64, u64), interval: (u64, u64)) -> String {
        format!(
            "pos:\t0\nflags:\t02004002\nmnt_id:\t15\nino:\t1057\nclockid: 1\nticks: 0\nsettime flags: 00\n\
             it_value: ({}, {})\nit_interval: ({}, {})\n",
            value.0, value.1, interval.0, interval.1
        )
    }

    pub fn epoll(watched: &[u64]) -> String {
        let mut s = "pos:\t0\nflags:\t02000002\nmnt_id:\t15\nino:\t1057\n".to_owned();
        for fd in watched {
            s += &format!("tfd: {fd:>8} events:       19 data:                0  pos:0 ino:421 sdev:f\n");
        }
        s
    }
}

#[test]
fn fdinfo_parses_timerfds_and_epoll_watch_lists() {
    assert_eq!(
        timerfd(&fdinfo::timerfd((59, 999_862_233), (0, 0))),
        Some((Duration::new(59, 999_862_233), Duration::ZERO))
    );
    assert_eq!(
        timerfd(&fdinfo::timerfd((0, 0), (0, 500_000_000))),
        Some((Duration::ZERO, Duration::from_millis(500)))
    );
    // An eventfd, a signalfd and an epoll instance are no timerfds.
    assert_eq!(
        timerfd("pos:\t0\nflags:\t02\nmnt_id:\t15\nino:\t9\neventfd-count:        0\neventfd-id: 3\n"),
        None
    );
    assert_eq!(timerfd("pos:\t0\nflags:\t02\nsigmask:\t0000000000004000\n"), None);
    assert_eq!(timerfd(&fdinfo::epoll(&[14])), None);
    assert_eq!(epoll_watches(&fdinfo::epoll(&[14, 3, 120])), [14, 3, 120]);
    assert!(epoll_watches(&fdinfo::timerfd((1, 0), (0, 0))).is_empty());
    assert!(watched_link("anon_inode:[timerfd]") && watched_link("anon_inode:[eventpoll]"));
    assert!(!watched_link("anon_inode:[eventfd]") && !watched_link("socket:[1234]"));
}

/// A look of GPUI's timer thread blocked in `epoll_pwait(11, …, -1)` on an epoll watching timerfd 14 with `left`.
#[cfg(test)]
fn timer_look(left: (u64, u64)) -> Look {
    Look {
        threads: vec![
            (
                "Timer".to_owned(),
                "281 0xb 0x7ff0 0x400 0xffffffff 0x0 0x8 0x1 0x2".to_owned(),
            ),
            (
                "main".to_owned(),
                "281 0x5 0x7ff0 0x400 0xffffffff 0x0 0x8 0x1 0x2".to_owned(),
            ),
        ],
        fds: vec![
            (5, fdinfo::epoll(&[6, 8])),
            (11, fdinfo::epoll(&[10, 14])),
            (14, fdinfo::timerfd(left, (0, 0))),
            (21, fdinfo::timerfd((0, 0), (0, 0))),
        ],
    }
}

#[test]
fn timers_find_armed_timerfds_and_their_waiters() {
    let t = Timers::of(&[timer_look((59, 900_000_000)), timer_look((59, 800_000_000))]);
    assert!(t.timed.is_empty() && t.threads == 2);
    assert_eq!(
        t.armed,
        [Armed {
            fd: 14,
            waiters: vec!["Timer".to_owned()],
            left: vec![Duration::new(59, 900_000_000), Duration::new(59, 800_000_000)],
            interval: Duration::ZERO,
        }]
    );
    // Disarmed timerfds hold nothing.
    let idle = Timers::of(&[timer_look((0, 0))]);
    assert!(idle.armed.is_empty() && idle.within(Allowed::Nothing));
    assert!(!t.within(Allowed::Nothing), "an armed timerfd is a timer");
    let r = timer_row("App", &t, Allowed::MinuteTick, "n");
    assert_eq!(
        (r.verdict, r.budget.as_str(), r.measured.as_str()),
        (
            Verdict::Pass,
            "only the focused 60 s tick",
            "0 of 2 threads in a timed wait; 1 armed timerfd: fd 14 (waited on by Timer), 59.9 s left, one-shot"
        )
    );
}

#[test]
fn only_one_counting_down_minute_deadline_passes_as_the_tick() {
    let of = |lefts: &[(u64, u64)]| Timers::of(&lefts.iter().map(|&l| timer_look(l)).collect::<Vec<_>>());
    assert!(
        of(&[(0, 300_000_000), (59, 950_000_000), (59, 850_000_000)]).within(Allowed::MinuteTick),
        "fired, re-armed"
    );
    assert!(of(&[(60, 0)]).within(Allowed::MinuteTick));
    assert!(!of(&[(60, 1)]).within(Allowed::MinuteTick), "longer than a minute");
    assert!(
        !of(&[(0, 400_000_000), (0, 450_000_000)]).within(Allowed::MinuteTick),
        "a short re-armed timer"
    );
    assert!(
        !of(&[(0, 100_000_000), (59, 900_000_000), (0, 50_000_000), (59, 950_000_000)]).within(Allowed::MinuteTick),
        "re-armed twice in a second"
    );
    let mut repeating = timer_look((30, 0));
    repeating.fds[2].1 = fdinfo::timerfd((30, 0), (30, 0));
    assert!(
        !Timers::of(&[repeating]).within(Allowed::MinuteTick),
        "an interval timer"
    );
    let mut two = timer_look((30, 0));
    two.fds[3].1 = fdinfo::timerfd((10, 0), (0, 0));
    let two = Timers::of(&[two]);
    assert_eq!(two.armed.len(), 2);
    assert!(!two.within(Allowed::MinuteTick), "a second armed timerfd");
    assert!(two.armed[1].waiters.is_empty());
    let mut waiting = timer_look((30, 0));
    waiting.threads[1].1 = "232 0x5 0x7ff0 0x400 0x10 0x0 0x0 0x1 0x2".to_owned();
    assert!(
        !Timers::of(&[waiting]).within(Allowed::MinuteTick),
        "a timed wait besides the tick"
    );
    let r = timer_row("Daemon", &of(&[(0, 400_000_000)]), Allowed::Nothing, "n");
    assert_eq!((r.verdict, r.budget.as_str()), (Verdict::Fail, "0"));
}

#[test]
fn look_script_output_parses_per_pid_and_look() {
    let out = "T 1 40\tmain\t281 0x5 0x7ff0 0x400 0xffffffff 0x0 0x8 0x1 0x2\n\
               F 1 40\t5\tpos:\t0;flags:\t02;tfd:       14 events:       19 data:                0;\n\
               F 1 40\t14\tclockid: 1;it_value: (12, 5);it_interval: (0, 0);\n\
               T 2 40\tmain\trunning\n\
               T 1 41\tTimer\t230 0x1 0x0 0x7ff0 0x0 0x0 0x0 0x1 0x2\n\
               T 1 99\tother\trunning\n\
               T 3 40\tlate\trunning\n\
               garbage\n";
    let looks = parse_looks(out, &[40, 41], 2);
    assert_eq!(looks.len(), 2);
    assert_eq!(
        looks[0][0].threads,
        [(
            "main".to_owned(),
            "281 0x5 0x7ff0 0x400 0xffffffff 0x0 0x8 0x1 0x2".to_owned()
        )]
    );
    assert_eq!(
        looks[0][0].fds[1],
        (14, "clockid: 1\nit_value: (12, 5)\nit_interval: (0, 0)\n".to_owned())
    );
    assert_eq!(looks[0][1].threads, [("main".to_owned(), "running".to_owned())]);
    let t = Timers::of(&looks[0]);
    assert_eq!(
        (t.armed[0].fd, t.armed[0].waiters.as_slice()),
        (14, ["main".to_owned()].as_slice())
    );
    assert_eq!(Timers::of(&looks[1]).timed, ["Timer (nanosleep)"]);
    let script = look_script(&[40, 41], 10);
    assert!(
        script.contains("for p in 40 41;") && script.contains("-le 10"),
        "{script}"
    );
}
