//! The WSL rows of M1.X2 (Windows, `ZOOKEEPR_PERF_WSL_DISTRO` names a throwaway distro): the musl core is piped
//! into the distro, and a test client talks to it over `wsl.exe -d <distro> --exec … core connect`, the app's WSL
//! bridge. `cat` 100 MB and attach paint go over that pipe; `RssAnon` and context switches of the in-distro daemon,
//! `core connect` and keeper come from the distro's `/proc` (read through `wsl.exe`); the Windows-side `wsl.exe`
//! bridge and keeper from `SystemProcessInformation`. The product total runs the real app with the native and the
//! WSL environment.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

use serde_json::json;
use zookeepr_testkit::{Instance, Must, PATIENCE, TestApp, TestHome, bin_dir, emit, sys_windows, wait_for};

use super::windows::{CAT_LIMIT, GPUI_WINDOW, bridges_of, launch_app, mb, memory, sample, show_memory, stop_app};
use super::*;

/// The core and the fixtures inside the distro.
const ROOT: &str = "/root/zk-perf";
/// The folder project every in-distro terminal starts in (terminals belong to a project, 2026-12-14).
const PROJECT: &str = "/root/zk-perf/project";

/// One in-distro `zookeepr` process: pid, role, `RssAnon` and `VmRSS` in MB, context switches over its threads.
#[derive(Clone, Debug)]
struct Guest {
    pid: u32,
    role: &'static str,
    anon: f64,
    rss: f64,
    switches: u64,
}

/// Lists the distro's processes whose command line runs `zookeepr core …`, the command line last ([`guest_role`]
/// classifies it). The pattern carries escaped spaces, so this script's own command line (and its subshells') never
/// matches it.
const PROBE: &str = r#"for d in /proc/[0-9]*; do p=${d#/proc/}; [ "$p" = "$$" ] && continue
c=$(tr '\0' ' ' < $d/cmdline 2>/dev/null) || continue
case "$c" in *zookeepr\ core\ *) ;; *) continue;; esac
a=$(awk '/^RssAnon/{print $2}' $d/status); v=$(awk '/^VmRSS/{print $2}' $d/status)
s=$(cat $d/task/*/status 2>/dev/null | awk '/ctxt_switches/{s+=$2} END{print s+0}')
echo "$p $a $v $s $c"; done"#;

fn wsl_exe() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(
        || PathBuf::from("wsl.exe"),
        |r| PathBuf::from(r).join("System32").join("wsl.exe"),
    )
}

pub(super) struct Distro {
    name: String,
}

impl Distro {
    pub(super) fn new(name: &str) -> Distro {
        Distro { name: name.to_owned() }
    }

    fn wsl(&self) -> Command {
        let mut cmd = Command::new(wsl_exe());
        cmd.args(["-d", &self.name, "--exec"]);
        cmd
    }

    /// `sh -c script` in the distro with `input` on its stdin; its stdout.
    fn sh(&self, script: &str, input: Option<&[u8]>) -> String {
        let mut cmd = self.wsl();
        cmd.args(["/bin/sh", "-c", script])
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().must("spawn wsl.exe");
        if let Some(bytes) = input {
            child
                .stdin
                .take()
                .must("stdin")
                .write_all(bytes)
                .must("pipe into the distro");
        }
        let out = child.wait_with_output().must("wait for wsl.exe");
        assert!(
            out.status.success(),
            "in {}: `{script}` failed: {}",
            self.name,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Writes `bytes` to `path` in the distro (mode 755, by a rename).
    fn put(&self, path: &str, bytes: &[u8]) {
        self.sh(
            &format!(
                "mkdir -p \"$(dirname {path})\" && cat > {path}.tmp && chmod 755 {path}.tmp && mv {path}.tmp {path}"
            ),
            Some(bytes),
        );
    }

    /// A client over `wsl.exe -d <distro> --exec env ZOOKEEPR_HOME=<home> <core> core connect`.
    fn connect(&self, home: &TestHome, zk_home: &str) -> TestApp {
        let mut cmd = self.wsl();
        cmd.args([
            "env",
            &format!("ZOOKEEPR_HOME={zk_home}"),
            &format!("{ROOT}/zookeepr"),
            "core",
            "connect",
        ]);
        let mut app = TestApp::connect_with(home, cmd, "app");
        app.ok("project.add", json!({"path": PROJECT, "folder": true}));
        app
    }

    /// Ends every `zookeepr` process of the distro (it is a throwaway one) and waits for the Windows-side keeper to
    /// follow: the next scenario starts clean. The bracket keeps the pattern from matching this script itself.
    fn stop_all(&self) {
        self.sh("pkill -f 'zookeepr[ ]core' ; true", None);
        wait_for("the Windows-side keeper to exit", PATIENCE, || {
            windows_keeper(&self.name).is_none().then_some(())
        });
    }

    fn guests(&self) -> Vec<Guest> {
        self.sh(PROBE, None)
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                let kib = |s: &str| s.parse::<f64>().ok().map(|k| k * 1024.0 / 1e6);
                Some(Guest {
                    pid: f.first()?.parse().ok()?,
                    role: guest_role(f.get(4..)?)?,
                    anon: kib(f.get(1)?)?,
                    rss: kib(f.get(2)?)?,
                    switches: f.get(3)?.parse().ok()?,
                })
            })
            .collect()
    }

    /// AC-BUD-01 for in-distro processes: per pid of `pids`, the threads caught in a timed wait over 10 samples
    /// 100 ms apart (`/proc/<pid>/task/*/syscall`, see `budget::wait_of`) and how many threads it has.
    fn timed(&self, pids: &[u32]) -> Vec<(Vec<String>, usize)> {
        let list: Vec<String> = pids.iter().map(u32::to_string).collect();
        let script = format!(
            "for i in 1 2 3 4 5 6 7 8 9 10; do for p in {}; do for t in /proc/$p/task/*; do \
             printf '%s %s\\t%s\\t%s\\n' \"$i\" \"$p\" \"$(cat $t/comm)\" \"$(cat $t/syscall)\"; done; done; \
             sleep 0.1; done",
            list.join(" ")
        );
        let out = self.sh(&script, None);
        pids.iter()
            .map(|pid| {
                let mut samples: Vec<Vec<(String, String)>> = vec![Vec::new(); 10];
                for line in out.lines() {
                    let f: Vec<&str> = line.splitn(3, '\t').collect();
                    let Some((i, p)) = f.first().and_then(|h| h.split_once(' ')) else {
                        continue;
                    };
                    let (Ok(i), Some(name), Some(call)) = (i.parse::<usize>(), f.get(1), f.get(2)) else {
                        continue;
                    };
                    if p == pid.to_string() && (1..=10).contains(&i) {
                        samples[i - 1].push(((*name).to_owned(), (*call).to_owned()));
                    }
                }
                let threads = samples.iter().map(Vec::len).max().unwrap_or(0);
                (super::budget::timed_threads(&samples), threads)
            })
            .collect()
    }

    /// The one in-distro process of `role`.
    fn guest(&self, role: &str) -> Guest {
        let all = self.guests();
        let mut of_role = all.iter().filter(|g| g.role == role);
        let one = of_role
            .next()
            .cloned()
            .must(format!("an in-distro `core {role}` (found {all:?})"));
        assert!(
            of_role.next().is_none(),
            "more than one in-distro `core {role}`: {all:?}"
        );
        one
    }
}

/// The Windows-side keeper of `distro`: the `wsl.exe -d <distro>` whose command line runs `core keepalive`.
fn windows_keeper(distro: &str) -> Option<u32> {
    sys_windows::process_counters()
        .into_iter()
        .filter(|p| p.name.eq_ignore_ascii_case("wsl.exe"))
        .find(|p| {
            sys_windows::command_line(p.pid)
                .is_some_and(|c| c.contains("core keepalive") && c.contains(&format!("-d {distro} ")))
        })
        .map(|p| p.pid)
}

fn show_guest(g: &Guest) -> String {
    format!("{:.1} MB RssAnon ({:.1} MB VmRSS)", g.anon, g.rss)
}

/// `sh -c` behind a read of the terminal's own input: the test releases it by typing a newline.
fn gated(app: &mut TestApp, then: &str) -> (String, u32) {
    let script = format!("stty -echo; read zk_go; {then}");
    let id = app.terminal(&["/bin/sh", "-c", &script], Some(std::path::Path::new(PROJECT)));
    let s = app.attach(&id, COLS, ROWS, true);
    app.until_painted(s);
    (id, s)
}

/// Every WSL row, with the core of `bin_dir()/linux/zookeepr` piped into `distro`.
pub(super) fn rows(k: &Knobs, distro: &Distro) -> Vec<Row> {
    let core = bin_dir().join("linux").join("zookeepr");
    let bytes = std::fs::read(&core).must(format!("{} (`just perf-win` stages the musl core)", core.display()));
    distro.stop_all();
    distro.sh(&format!("mkdir -p {PROJECT}"), None);
    distro.put(&format!("{ROOT}/zookeepr"), &bytes);
    distro.put(&format!("{ROOT}/cat.ansi"), &emit::ansi_mix(CAT_BYTES, 100));
    let mut fill = emit::ansi_mix(FILL_BYTES, 11);
    fill.extend_from_slice(b"\r\n\x1b[0mZKFULL");
    distro.put(&format!("{ROOT}/fill.ansi"), &fill);
    let mut alt = b"\x1b[?1049h".to_vec();
    alt.extend(emit::ansi_mix(20_000, 12));
    alt.extend_from_slice(b"\x1b[H\x1b[0mZKALT");
    distro.put(&format!("{ROOT}/alt.ansi"), &alt);

    let mut rows = guarded("WSL: `cat` 100 MB and attach paint (AC-BUD-12, AC-BUD-11)", || {
        throughput_and_paint(k, distro)
    });
    distro.stop_all();
    rows.extend(guarded(
        "WSL: idle and memory (AC-BUD-01, AC-BUD-02, AC-BUD-09)",
        || idle(k, distro),
    ));
    distro.stop_all();
    rows.extend(guarded("Product total, native + 1 WSL environment (AC-BUD-10)", || {
        product_total(k, distro, &core)
    }));
    distro.stop_all();
    rows
}

fn throughput_and_paint(k: &Knobs, distro: &Distro) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_wsl_cat").build();
    let mut app = distro.connect(&inst, &format!("{ROOT}/home-cat"));
    app.subscribe();
    let rate = |d: std::time::Duration| CAT_BYTES as f64 / 1e6 / d.as_secs_f64();
    let cat = format!("exec cat {ROOT}/cat.ansi");
    let (mut detached, mut visible) = (Vec::new(), Vec::new());
    for _ in 0..CAT_RUNS {
        let (id, s) = gated(&mut app, &cat);
        let start = Instant::now();
        app.input(s, b"\n");
        app.detach(s);
        app.until_within("the detached WSL cat to exit", CAT_LIMIT, |a| exited(a, &id));
        detached.push(rate(start.elapsed()));
        app.ok("terminal.close", json!({"id": id}));

        let (id, s) = gated(&mut app, &cat);
        let start = Instant::now();
        app.input(s, b"\n");
        app.until_within("the visible WSL cat to end", CAT_LIMIT, |a| {
            a.mirror(s).closed.is_some()
        });
        visible.push(rate(start.elapsed()));
        app.mirrors.remove(&s);
        app.ok("terminal.close", json!({"id": id}));
    }
    let mut measure = |file: &str, marker: &str| {
        let (id, s) = gated(&mut app, &format!("cat {ROOT}/{file}; exec cat"));
        app.input(s, b"\n");
        app.detach(s);
        wait_screen(&mut app, &id, marker);
        let (mut ms, mut lines, mut bytes) = (Vec::new(), 0, 0);
        for i in 0..k.samples {
            let start = Instant::now();
            let s = app.attach(&id, COLS, ROWS, false);
            app.until_painted(s);
            ms.push(start.elapsed().as_secs_f64() * 1000.0);
            if i == 0 {
                lines = app.mirror(s).text().lines().count();
                bytes = app.mirror(s).paint_bytes;
            }
            app.detach(s);
        }
        let ms = sorted(ms);
        (
            percentile(&ms, 95),
            show_latency(&ms, &format!("; {lines} lines, {} KiB painted", bytes / 1024)),
        )
    };
    let (p95, history) = measure("fill.ansi", "ZKFULL");
    let (_, alt) = measure("alt.ansi", "ZKALT");
    vec![
        row(
            "`cat` 100 MB, WSL environment, in-distro daemon parse, detached (AC-BUD-12)",
            "record",
            show_rates(&sorted(detached)),
            Verdict::Record,
            "a newline typed into the terminal releases `cat` of a file in the distro → the terminal's exit event over `wsl.exe`",
        ),
        row(
            "`cat` 100 MB, WSL environment, visible tab: daemon → `core connect` → `wsl.exe` → mirror",
            "record",
            show_rates(&sorted(visible)),
            Verdict::Record,
            "owner attach with crediting; ends at `CLOSE`; the mirror parses in the Windows test process",
        ),
        row(
            "Attach paint, full scrollback (the 10k-line row), over `wsl.exe` (AC-BUD-11)",
            "p95 < 150 ms",
            history,
            gate(p95 < 150.0),
            "`terminal.attach` sent → `PAINT_END` fed into the mirror, through the `wsl.exe` pipe",
        ),
        row(
            "Attach paint, alt-screen agent fixture, over `wsl.exe`",
            "record",
            alt,
            Verdict::Record,
            "a full alternate screen of the ANSI mix",
        ),
    ]
}

fn idle(k: &Knobs, distro: &Distro) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_wsl_idle").build();
    let mut app = distro.connect(&inst, &format!("{ROOT}/home-idle"));
    app.subscribe();
    for _ in 0..4 {
        app.terminal(&["/bin/sh", "-c", "exec cat"], Some(std::path::Path::new(PROJECT)));
    }
    let keeper = wait_for(
        "the Windows-side keeper (`wsl.exe … core keepalive`)",
        PATIENCE,
        || windows_keeper(&distro.name),
    );
    let roles = ["serve", "connect", "keepalive", "relay"];
    wait_for("the in-distro daemon, bridge, keeper and its relay", PATIENCE, || {
        let all = distro.guests();
        roles.iter().all(|r| all.iter().any(|g| g.role == *r)).then_some(())
    });
    let pids: Vec<u32> = roles.iter().map(|r| distro.guest(r).pid).collect();
    let windows = [app.pid(), keeper];
    let switches = || {
        let all = distro.guests();
        let mut out: Vec<u64> = pids
            .iter()
            .map(|p| all.iter().find(|g| g.pid == *p).map_or(0, |g| g.switches))
            .collect();
        out.extend(sample(&windows).into_iter().map(|s| s.0));
        out
    };
    window(k.settle);
    settle_quiet(&[], |_| switches());
    let mut rates = vec![Vec::new(); pids.len() + windows.len()];
    for _ in 0..IDLE_WINDOWS {
        let before = switches();
        window(k.idle);
        for (i, now) in switches().into_iter().enumerate() {
            rates[i].push(now.saturating_sub(before[i]) as f64 / k.idle.as_secs_f64());
        }
    }
    let mut rows = idle_rows(
        &[
            ("In-distro daemon", 0.1),
            ("In-distro `core connect`", 0.1),
            ("In-distro `core keepalive`", 0.1),
            ("In-distro interop relay of the keeper's `wsl.exe` (`/init`)", 0.1),
            ("Windows-side `wsl.exe` bridge", 0.1),
            ("Windows-side `wsl.exe` keeper", 0.1),
        ],
        &rates,
        k,
        "WSL environment; in-distro: `/proc` context switches through `wsl.exe`; Windows side: `SystemProcessInformation`",
    );
    let labels = [
        "In-distro daemon",
        "In-distro `core connect`",
        "In-distro `core keepalive`",
    ];
    for (label, (timed, threads)) in labels.into_iter().zip(distro.timed(&pids)) {
        rows.push(super::budget::timed_row(
            label,
            &timed,
            threads,
            "WSL environment, 4 quiet terminals; `/proc/<pid>/task/*/syscall` through `wsl.exe`, 10 samples 100 ms apart after the idle windows",
        ));
    }
    for (role, metric, limit) in [
        ("connect", "In-distro `core connect` memory (AC-BUD-09)", Some(5.0)),
        ("keepalive", "In-distro `core keepalive` memory (AC-BUD-09)", Some(5.0)),
        ("serve", "In-distro daemon memory, 4 quiet terminals", None),
        (
            "relay",
            "In-distro interop relay of the keeper's `wsl.exe` memory (`/init`)",
            None,
        ),
    ] {
        let g = distro.guest(role);
        rows.push(row(
            metric,
            &limit.map_or("record".to_owned(), |l| format!("≤ {l:.0} MB")),
            show_guest(&g),
            limit.map_or(Verdict::Record, |l| gate(g.anon <= l)),
            "RssAnon (private memory, D25a), after the idle windows",
        ));
    }
    for (pid, metric) in [
        (app.pid(), "Windows-side `wsl.exe` bridge memory"),
        (keeper, "Windows-side `wsl.exe` keeper memory"),
    ] {
        rows.push(row(
            metric,
            "record",
            show_memory(memory(pid)),
            Verdict::Record,
            "PrivateUsage",
        ));
    }
    rows
}

/// The app with the native and the WSL environment, settled: the sum of every process's private memory.
fn product_total(k: &Knobs, distro: &Distro, core: &std::path::Path) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_total").build();
    let linux = inst.root().join("install").join("linux");
    std::fs::create_dir_all(&linux).must("create install\\linux");
    std::fs::copy(core, linux.join("zookeepr")).must("stage linux\\zookeepr beside the app");
    super::windows::show_only(&inst, Some(&distro.name));
    let child = launch_app(&inst, &[]);
    let pid = child.id();
    wait_for("the app's `wsl.exe` bridge", std::time::Duration::from_secs(90), || {
        sys_windows::process_counters()
            .into_iter()
            .find(|p| p.ppid == pid && p.name.eq_ignore_ascii_case("wsl.exe"))
            .map(|p| p.pid)
    });
    let native_bridge = wait_for("the app's native `core connect`", PATIENCE, || {
        bridges_of(pid).first().copied()
    });
    let keeper = wait_for("the Windows-side keeper", std::time::Duration::from_secs(90), || {
        windows_keeper(&distro.name)
    });
    wait_for("the in-distro daemon, bridge, keeper and its relay", PATIENCE, || {
        let all = distro.guests();
        ["serve", "connect", "keepalive", "relay"]
            .iter()
            .all(|r| all.iter().any(|g| g.role == *r))
            .then_some(())
    });
    window(k.settle.max(std::time::Duration::from_secs(10)));
    // The first bridge can end while the app deploys the core and reconnects: take the one alive now.
    let wsl_bridge = wait_for("the app's settled `wsl.exe` bridge", PATIENCE, || {
        sys_windows::process_counters()
            .into_iter()
            .find(|p| p.ppid == pid && p.name.eq_ignore_ascii_case("wsl.exe"))
            .map(|p| p.pid)
    });
    let daemon = inst.daemon().pid;
    assert!(
        !sys_windows::top_windows(pid, GPUI_WINDOW).is_empty(),
        "the app shows no window"
    );
    let windows: Vec<(&str, u32)> = vec![
        ("app", pid),
        ("native daemon", daemon),
        ("native bridge", native_bridge),
        ("`wsl.exe` bridge", wsl_bridge),
        ("`wsl.exe` keeper", keeper),
    ];
    let all = sys_windows::process_counters();
    let mut parts: Vec<String> = Vec::new();
    let mut total = 0.0;
    for (label, p) in &windows {
        let m = mb(all
            .iter()
            .find(|c| c.pid == *p)
            .must(format!("{label} {p}"))
            .private_bytes);
        total += m;
        parts.push(format!("{label} {m:.1}"));
    }
    for g in distro.guests() {
        total += g.anon;
        parts.push(format!("in-distro {} {:.1}", g.role, g.anon));
    }
    stop_app(child);
    vec![row(
        "Product total, native + 1 WSL environment, window open (AC-BUD-10)",
        "≤ 280 MB",
        format!("{total:.1} MB ({})", parts.join(", ")),
        gate(total <= 280.0),
        "PrivateUsage of the Windows processes + RssAnon of the in-distro ones; the app deployed the core itself; no terminal; the WSL VM itself is not counted",
    )]
}
