//! The jump of the search into a distro that is started for it, and what ends it.

use super::*;

/// AC-PAL-18 through the root against a real core: the search on a tab of a stopped distro (listed from its
/// snapshot) selects the distro and asks to start it; confirming starts its core, and once its lists arrive the
/// jump is made to the chosen tab, not the distro's first one.
#[test]
fn ac_pal_18_go_to_session_in_a_stopped_distro_jumps_once_started() {
    go_to_stopped(None);
}

/// AC-PAL-18: what he opens or writes while the distro starts stays, and the jump is over.
#[cfg(unix)]
#[test]
fn what_he_does_while_a_distro_starts_stays() {
    let (mut driver, root, home) = go_to_stopped(Some(("the palette", |d| {
        d.keys("ctrl-shift-p").type_text("wo");
    })));
    let open = driver.cx.update(|cx| {
        let step = root.read(cx).palette()?.read(cx).palette().query().to_owned();
        Some(step)
    });
    assert_eq!(open.as_deref(), Some("wo"));
    let told = |d: &mut Driver| {
        d.cx.update(|cx| root.read(cx).notice().map(|notice| notice.text.clone()))
    };
    assert!(told(&mut driver).is_some_and(|text| text.contains("It was not opened")));

    // Its core has its turn again.
    drop((driver, root, home));

    let (mut driver, root, home) = go_to_stopped(Some(("the settings", |d| {
        d.click("rail.config");
    })));
    assert!(driver.cx.update(|cx| root.read(cx).settings().is_some()));

    drop((driver, root, home));

    // He goes to another tab and back: that is where he wants to be.
    go_to_stopped(Some(("a tab he chose", |d| {
        d.keys("ctrl-tab").keys("ctrl-tab");
    })));
}

type Meanwhile = (&'static str, fn(&mut Driver));

/// The jump of the search to a tab of a stopped distro that is started; `meanwhile` he does something else.
fn go_to_stopped(meanwhile: Option<Meanwhile>) -> (Driver, Entity<RootView>, crate::conn::Home) {
    use std::process::{Command, Stdio};

    use crate::conn::Home;
    use crate::harness::{fake_core::Client, zookeepr_bin};

    let mut home = Home::new();
    let env = home.env();
    let cli = |args: &[&str]| -> serde_json::Value {
        let out = Command::new(zookeepr_bin())
            .args(args)
            .env_clear()
            .envs(env.clone())
            .stdin(Stdio::null())
            .output()
            .expect("zookeepr");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
        let reply: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
        reply["result"].clone()
    };
    // The core starts as the app starts one, through a `core connect` link in a job of its own, from which the daemon
    // breaks away. The CLI's autostart from this process would break away from the test's job, which a job that
    // forbids breakaway (a CI runner's, cargo's) refuses with `breakaway_denied` (D10).
    let core = Client::open(&home.spec().launch.expect("launch"), home.state().join("core.log"));
    home.pids.push(core.pid);
    let project = home.add_project();
    let project = project.to_str().expect("UTF-8");
    let first = cli(&["terminal", "new", "--cwd", project])["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let target = cli(&["terminal", "new", "--cwd", project])["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let dir = state_dir(match meanwhile {
        None => "env-snapshot-goto-stopped",
        Some(_) => "env-snapshot-goto-meanwhile",
    });
    seed_arch(
        &dir,
        (
            Vec::new(),
            Vec::new(),
            vec![tab("wsl:Arch", &first, project), tab("wsl:Arch", &target, project)],
        ),
    );
    let distros = vec![Distro {
        name: "Arch".into(),
        state: EnvState::Stopped,
        guid: None,
    }];
    let (mut driver, root) = open(Backend::NoGpu, &dir, Some(config(distros)));
    let mut arch_launch = home.spec().launch.expect("launch");
    arch_launch.label = "Arch".into();
    let gate = dir.join("goes-on");
    if meanwhile.is_some() {
        // It starts once he has done what he does.
        let script = r#"while [ ! -e "$0" ]; do /bin/sleep 0.02; done; exec "$@""#;
        let program = std::mem::replace(&mut arch_launch.program, "/bin/sh".into());
        let before = ["-c".into(), script.into(), gate.clone().into(), program.into()];
        arch_launch.args.splice(0..0, before);
    }
    connect(
        &mut driver,
        &root,
        vec![
            spec("native", "native", None),
            spec("wsl:Arch", "Arch", Some(arch_launch)),
        ],
    );
    driver.keys("ctrl-shift-o");
    driver.type_text(&format!("tab {target}"));
    driver.keys("enter");
    assert_eq!(
        driver.cx.update(|cx| root.read(cx).selected_env().map(str::to_owned)),
        Some("wsl:Arch".into())
    );
    let mode = driver
        .cx
        .update(|cx| root.read(cx).palette().map(|p| p.read(cx).palette().mode().clone()));
    assert!(
        matches!(mode, Some(Mode::Confirm { .. })),
        "the start is asked first: {mode:?}"
    );
    assert_eq!(
        active_tab(&mut driver, &root).as_deref(),
        Some(first.as_str()),
        "the distro's first tab shows until the jump"
    );
    driver.keys("enter");
    let started = std::time::Instant::now();
    if let Some((what, does)) = meanwhile {
        does(&mut driver);
        std::fs::write(&gate, "").expect("the gate");
        let connected = |d: &mut Driver| {
            d.cx.update(|cx| {
                let root = root.read(cx);
                root.phase() == Some(zookeepr_app::vm::conn_state::Phase::Connected)
                    && root.terminals().len() == 2
                    && !root.requests_pending()
                    && !root.inbox_pending()
            })
        };
        while !connected(&mut driver) {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{what}: it never connected"
            );
            driver.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
        driver.capture();
        assert_ne!(
            active_tab(&mut driver, &root).as_deref(),
            Some(target.as_str()),
            "{what}"
        );
        return (driver, root, home);
    }
    while active_tab(&mut driver, &root).as_deref() != Some(target.as_str()) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the jump never reached {target} (first {first}): active {:?}",
            active_tab(&mut driver, &root)
        );
        driver.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    (driver, root, home)
}
