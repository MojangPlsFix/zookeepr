//! E2E-11 · Managed-terminal CLI without a reachable socket (M1: `zookeepr project list`; M3: `zookeepr status`; M4:
//! the usage reporter with no daemon). Each case runs as a command line typed into a real terminal and through
//! `Cli::managed` with that terminal's environment. Windows runs cases 1, 2 and 4 (no mode-000 directory there),
//! typed into a PowerShell tab.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr_testkit::wire::{socket_kind, stale_socket};
use zookeepr_testkit::{Cli, Instance, TestApp, zk_journey};

const HINT: &str = "escalated permissions";

/// The names in `<state>`, to show a managed call created nothing there.
fn state_names(inst: &Instance) -> BTreeSet<String> {
    std::fs::read_dir(inst.state())
        .expect("state dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

fn assert_denied(error: &Value, case: &str) {
    assert_eq!(error["code"], "sandbox_denied", "{case}: {error}");
    let hint = error["hint"].as_str().unwrap_or_default();
    assert!(hint.contains(HINT), "{case}: hint {hint:?}");
}

/// A managed case: name, socket, extra variables.
type Case = (&'static str, PathBuf, Vec<(&'static str, &'static str)>);

fn cases(inst: &Instance) -> Vec<Case> {
    let missing = inst.path("run/missing.sock");
    let stale = inst.path("test/stale.sock");
    stale_socket(&stale).expect("bind the stale socket");
    let mut cases = vec![("ENOENT", missing, vec![]), ("ECONNREFUSED", stale, vec![])];
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = inst.path("test/locked");
        std::fs::create_dir(&locked).expect("locked dir");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod 000");
        cases.push(("EACCES", locked.join("core.sock"), vec![]));
    }
    cases.push((
        "EPERM",
        inst.socket().to_path_buf(),
        vec![("ZOOKEEPR_TEST_FAULT", "connect.eperm")],
    ));
    cases
}

/// The verbs each case runs: the M1 one and the M3 `status` form (AC-SEC-17).
const VERBS: [&[&str]; 2] = [&["project", "list"], &["status"]];

/// `zookeepr <verb>` as typed into the eval shell, with `ZOOKEEPR_SOCKET=<socket>` and `extra` for this one
/// command.
fn typed(socket: &Path, extra: &[(&str, &str)], verb: &[&str]) -> String {
    let socket = socket.to_str().unwrap();
    let verb = verb.join(" ");
    #[cfg(unix)]
    {
        use zookeepr_testkit::sh_quote;
        let vars: String = extra.iter().map(|(k, v)| format!("{k}={} ", sh_quote(v))).collect();
        format!("ZOOKEEPR_SOCKET={} {vars}zookeepr {verb}", sh_quote(socket))
    }
    #[cfg(windows)]
    {
        // `$env:` is the shell process's own environment: set for the call, then put back.
        use zookeepr_testkit::ps_quote;
        let set: String = extra
            .iter()
            .map(|(k, v)| format!("$env:{k} = {}; ", ps_quote(v)))
            .collect();
        let unset: String = extra.iter().map(|(k, _)| format!("; Remove-Item env:{k}")).collect();
        format!(
            "$zk_o = $env:ZOOKEEPR_SOCKET; $env:ZOOKEEPR_SOCKET = {}; {set}zookeepr {verb}; $env:ZOOKEEPR_SOCKET = $zk_o{unset}",
            ps_quote(socket)
        )
    }
}

zk_journey! {
    id = "E2E-11", milestone = "M1", platforms = "linux,windows", tier = "fast",
    fn e2e_11_managed_cli_sandbox_denied(j) {
        #[cfg(unix)]
        assert!(rustix::process::geteuid().as_raw() != 0, "E2E-11 never runs as root (E2E.md §2.12 rule 9)");
        let inst = j.instance(|b| b);
        let mut app = TestApp::connect(&inst);
        let t = app.shell("");
        let stream = app.attach(&t, 120, 32, true);
        app.until_painted(stream);
        let tenv = app.terminal_env(&t);
        assert_eq!(tenv.get("ZOOKEEPR_SOCKET").map(Path::new), Some(inst.socket()), "a managed terminal");
        let daemon = inst.daemon();
        let serving: Vec<u32> = inst.serve_processes().iter().map(|p| p.pid).collect();
        assert_eq!(serving, vec![daemon.pid]);
        let state = state_names(&inst);

        for (case, socket, extra) in cases(&inst) {
            let stale_before = socket_kind(&socket);
            j.step(
                &format!("{case}: sandbox_denied, nothing spawned"),
                &["AC-CLI-05", "AC-SEC-07", "AC-SEC-17", "AC-CORE-52"],
                || {
                    for verb in VERBS {
                        let mut cli = Cli::managed(&inst, &tenv).socket(&socket).args(verb.iter().copied());
                        for (k, v) in &extra {
                            cli = cli.env(k, *v);
                        }
                        let out = cli.run();
                        assert_denied(out.assert_err("sandbox_denied"), &format!("{case} {verb:?}"));

                        let typed = app.run_in_shell(stream, &typed(&socket, &extra, verb));
                        assert_eq!(typed.exit, 3, "{case} {verb:?} in the terminal: {typed:?}");
                        let envelope = typed.json();
                        assert_eq!(envelope["ok"], false);
                        assert_denied(&envelope["error"], &format!("{case} {verb:?} in the terminal"));
                    }

                    assert_eq!(socket_kind(&socket), stale_before, "{case}: the socket path is untouched");
                    if case != "EACCES" {
                        let dir = socket.parent().unwrap();
                        for name in ["core.lock", "spawn.lock"] {
                            assert!(dir == inst.state() || !dir.join(name).exists(), "{case}: {name} next to the bogus socket");
                        }
                    }
                    assert_eq!(state_names(&inst), state, "{case}: nothing new in <state>");
                    let now: Vec<u32> = inst.serve_processes().iter().map(|p| p.pid).collect();
                    assert_eq!(now, serving, "{case}: no core serve started");
                    assert!(inst.daemon().same_process(&daemon), "{case}: the daemon is the same process");
                },
            );
        }
        drop(app);
        inst.assert_sentinels_untouched();

        let quiet = j.instance(|b| b);
        j.step("the statusline reporter with no daemon is silent and starts none", &["AC-CORE-53", "AC-USE-10"], || {
            let limits = r#"{"rate_limits":{"five_hour":{"used_percentage":1}}}"#;
            for input in ["{}", limits] {
                let mut cmd = quiet.command(quiet.zookeepr());
                cmd.args(["usage", "report-claude"])
                    .env("ZOOKEEPR_TERMINAL_ID", "t_00000001")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                let started = std::time::Instant::now();
                let mut child = cmd.spawn().expect("run the reporter");
                std::io::Write::write_all(&mut child.stdin.take().expect("stdin"), input.as_bytes()).expect("stdin");
                let out = child.wait_with_output().expect("the reporter ends");
                let took = started.elapsed();
                assert!(out.status.success(), "{input}: {:?}", out.status);
                assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{input}: {out:?}");
                assert!(took < std::time::Duration::from_millis(200), "{input}: took {took:?}");
            }
            assert!(quiet.serve_processes().is_empty(), "no core serve for <h>");
            assert_eq!(socket_kind(quiet.socket()), None, "no socket");
            for path in [quiet.layout().core_lock(), quiet.layout().spawn_lock()] {
                assert!(!path.exists(), "{} exists", path.display());
            }
        });

        let control = j.instance(|b| b);
        j.step("control: unmanaged over a missing socket autostarts exactly one daemon", &["AC-CORE-03"], || {
            assert!(control.try_daemon().is_none());
            assert_eq!(control.cli().args(["project", "list"]).run().assert_ok(), &json!([]));
            let serving = control.serve_processes();
            assert_eq!(serving.len(), 1, "{serving:?}");
            let daemon = control.daemon();
            let exe = daemon.exe().expect("daemon exe");
            assert!(exe.starts_with(&control.layout().core), "runs from the versioned copy: {}", exe.display());
            assert_eq!(exe.file_name().and_then(|n| n.to_str()), Some(format!("zookeepr{}", std::env::consts::EXE_SUFFIX).as_str()));
            for path in [control.layout().core_lock(), control.layout().spawn_lock()] {
                assert!(path.exists(), "{} exists", path.display());
            }
            assert_eq!(socket_kind(control.socket()), Some(true), "the socket exists");
        });
        j.step("control: unmanaged over a stale socket autostarts exactly one daemon", &["AC-CORE-03", "AC-CORE-06"], || {
            let mut old = control.daemon();
            old.kill9();
            old.wait_exit(zookeepr_testkit::PATIENCE);
            assert_eq!(socket_kind(control.socket()), Some(true), "the stale socket remains");
            assert_eq!(control.cli().args(["project", "list"]).run().assert_ok(), &json!([]));
            assert_eq!(control.serve_processes().len(), 1);
            assert!(!control.daemon().same_process(&old));
        });
    }
}
