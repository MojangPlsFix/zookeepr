//! M2.D2 through the root: an environment is drawn from its `envs/*.json` snapshot at start, before (or without)
//! its core answering. A stopped core shows the cached tree and tabs stale, muted and dimmed; a stopped distro's
//! panel shows its cached tree in `muted` without git counters under its notice, never starting it; and the
//! per-environment selection (project, worktree, tab) comes back after a restart. AC-STATE-25, AC-RAIL-19.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gpui::{AppContext as _, Entity};
use serde_json::json;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::conn::{Item, Launch};
use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::window::{AppConfig, StdUiFs};
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_app::vm::distro_list::Registered;
use zookeepr_app::vm::env_snapshot::{EnvKey, Snapshots};
use zookeepr_app::vm::palette::Mode;
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_app::vm::ui_state::{UiFs, UiStore};
use zookeepr_proto::handshake::{Handshake, Persistence};
use zookeepr_proto::model::{ProjectView, Worktree};
use zookeepr_proto::msg::{DaemonMsg, Event, EventBody, RecordKind, Reply, Response, Settings, TerminalInfo};

use crate::harness::{
    Backend, Spec, case,
    fake_core::config,
    render::{Driver, new_context},
    scenario::Fixture,
};
use crate::panel::state_dir;
use crate::root_wiring::through_root::silent;
use crate::state_banner::welcome;
use crate::tree::{has_ink, part, row};

const WINDOW: (f32, f32) = (1280.0, 800.0);
const ARCH_GUID: &str = "{0A0A0A0A-1111-4222-8333-444455556666}";

fn project(env: &str, id: &str, name: &str) -> ProjectView {
    serde_json::from_value(
        json!({"env": env, "id": id, "name": name, "root": format!("/src/{name}"),
                                  "kind": "git", "order": 0}),
    )
    .expect("project")
}

fn worktree(env: &str, id: &str, project: &str, path: &str, main: bool) -> Worktree {
    serde_json::from_value(
        json!({"id": id, "project": project, "env": env, "name": path.rsplit('/').next(),
                                  "path": path, "main": main, "order": 0, "branch": "main",
                                  "status": {"ahead": 2, "unstaged": 3}}),
    )
    .expect("worktree")
}

pub(crate) fn tab(env: &str, id: &str, worktree: &str) -> TerminalInfo {
    serde_json::from_value(
        json!({"id": id, "title": format!("tab {id}"), "env": env, "cwd": worktree,
                                  "worktree": worktree, "kind": "shell", "running": true,
                                  "persistence": "durable"}),
    )
    .expect("tab")
}

/// An environment's projects, worktrees and tabs.
pub(crate) type Lists = (Vec<ProjectView>, Vec<Worktree>, Vec<TerminalInfo>);

/// One environment's cached lists: project `<p>` with its main checkout and `<p>.wt/x`; two tabs in `x`, one in
/// the main checkout.
pub(crate) fn lists(env: &str, p: &str, w: [&str; 2], t: [&str; 3]) -> Lists {
    let (main, x) = (format!("/src/{p}"), format!("/src/{p}.wt/x"));
    let projects = vec![project(env, p, "pkgbuilds")];
    let worktrees = vec![worktree(env, w[0], p, &main, true), worktree(env, w[1], p, &x, false)];
    let tabs = vec![tab(env, t[0], &main), tab(env, t[1], &x), tab(env, t[2], &x)];
    (projects, worktrees, tabs)
}

/// Writes environment `key`'s snapshot into state dir `dir`, as an earlier run of the app did.
pub(crate) fn seed(dir: &Path, key: EnvKey, (projects, worktrees, tabs): Lists) {
    let store = UiStore::new(Box::new(StdUiFs), dir, std::process::id());
    let mut snapshots = Snapshots::default();
    snapshots.open(&store, key.clone(), 0);
    snapshots.update(&key.id, &projects, &worktrees, &tabs, 0);
    assert!(snapshots.flush(1_000).is_empty());
}

/// The snapshot of the distro `Arch`.
pub(crate) fn seed_arch(dir: &Path, lists: Lists) {
    let arch = EnvKey {
        id: "wsl:Arch".into(),
        name: "Arch".into(),
        guid: None,
    };
    seed(dir, arch, lists);
}

pub(crate) fn native_key() -> EnvKey {
    EnvKey {
        id: "native".into(),
        name: "native".into(),
        guid: None,
    }
}

/// The app root over the persisted state in `dir` (`ui.json`, `envs/`), with `config` as its [`AppConfig`].
pub(crate) fn open(backend: Backend, dir: &Path, config: Option<AppConfig>) -> (Driver, Entity<RootView>) {
    open_on(Box::new(StdUiFs), backend, dir, config)
}

/// [`open`] with the app's state files on `fs`.
pub(crate) fn open_on(
    fs: Box<dyn UiFs>,
    backend: Backend,
    dir: &Path,
    config: Option<AppConfig>,
) -> (Driver, Entity<RootView>) {
    let (mut cx, missing) = new_context(backend);
    let mut store = UiStore::new(fs, dir, std::process::id());
    let loaded = store.load(0);
    let notifies = Rc::new(Cell::new(0));
    let slot = Rc::new(RefCell::new(None));
    let built = slot.clone();
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), move |window, cx| {
        if let Some(config) = config {
            cx.set_global(config);
        }
        let root = cx.new(|cx| {
            let mut root = RootView::new(loaded.state, Some(store), window, cx);
            root.show_layout(cx);
            root
        });
        *built.borrow_mut() = Some(root.clone());
        root
    });
    let root = slot.borrow_mut().take().expect("root view built");
    let fixture = Fixture {
        id: "c3-main".into(),
        available: "M2".into(),
        base: None,
        scene: "app-root".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    (driver, root)
}

pub(crate) fn connect(driver: &mut Driver, root: &Entity<RootView>, envs: Vec<EnvSpec>) {
    driver
        .cx
        .update_window(driver.window, |_, window, cx| {
            root.update(cx, |r, cx| r.connect(envs, Settings::default(), window, cx))
        })
        .unwrap_or_else(|e| panic!("connect: {e:#}"));
    driver.frame();
}

/// A `core connect` that cannot start: the core is stopped and stays unreachable.
fn stopped_core(dir: &Path) -> Launch {
    Launch {
        label: "native".into(),
        program: dir.join("no-zookeepr-here"),
        args: Vec::new(),
        env: Vec::new(),
        clear_env: false,
        deploy: None,
        zookeepr: None,
    }
}

pub(crate) fn spec(id: &str, name: &str, launch: Option<Launch>) -> EnvSpec {
    EnvSpec {
        id: id.into(),
        name: name.into(),
        launch,
    }
}

fn stale(driver: &mut Driver, root: &Entity<RootView>) -> bool {
    driver.cx.update(|cx| root.read(cx).projects().read(cx).is_stale())
}

fn current_worktree(driver: &mut Driver, root: &Entity<RootView>) -> Option<String> {
    driver.cx.update(|cx| {
        root.read(cx)
            .projects()
            .read(cx)
            .tree()
            .selected_id()
            .map(str::to_owned)
    })
}

fn active_tab(driver: &mut Driver, root: &Entity<RootView>) -> Option<String> {
    driver.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned))
}

/// AC-ERR-04: a file that holds another distro's list is an error whose kept part, which a report would send, names
/// neither distro; the log says which.
#[test]
fn a_foreign_snapshot_names_its_distros_only_in_the_log() {
    let dir = state_dir("env-snapshot-foreign");
    seed_arch(&dir, (Vec::new(), Vec::new(), Vec::new()));
    let mut files = std::fs::read_dir(dir.join("envs")).expect("envs").flatten();
    let file = files.next().expect("Arch's file").path();
    let text = std::fs::read_to_string(&file).expect("read");
    std::fs::write(&file, text.replace("wsl:Arch", "wsl:Secret")).expect("write");

    let log = dir.join("app.log");
    let writer = std::fs::File::create(&log).expect("log");
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(writer))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let (mut driver, root) = open(Backend::NoGpu, &dir, None);
        connect(&mut driver, &root, vec![spec("wsl:Arch", "Arch", None)]);
    });
    let log = std::fs::read_to_string(log).expect("log");
    let line = log.lines().find(|line| line.contains("wsl:Secret")).expect(&log);
    let (kept, detail) = line.split_once(" detail=").expect(line);
    assert!(kept.contains("ERROR") && detail.contains("wsl:Arch"), "{line}");
    assert!(!kept.contains("Secret") && !kept.contains("Arch"), "{line}");
}

/// The app starts while its core is stopped: the cached tree and tabs paint at once, stale (muted) under the
/// disconnected dim, without git counters, and the snapshot is not rewritten by showing it.
#[test]
fn ac_state_25_stopped_core_paints_the_cached_tree_dimmed() {
    case(
        "ac_state_25_stopped_core_paints_the_cached_tree_dimmed",
        Some("AC-STATE-25"),
        "s-wsl-stopped",
        "probe",
        || {
            let dir = state_dir("env-snapshot-stopped-core");
            let (w, t) = (["w_000000a1", "w_000000a2"], ["t_00000001", "t_00000002", "t_00000003"]);
            seed(&dir, native_key(), lists("native", "p_0000000a", w, t));
            let before = std::fs::read(dir.join("envs/native.json")).expect("seeded");
            let (mut driver, root) = open(Backend::selected(), &dir, None);
            connect(
                &mut driver,
                &root,
                vec![spec("native", "native", Some(stopped_core(&dir)))],
            );
            let phase = driver.cx.update(|cx| root.read(cx).phase());
            assert!(matches!(phase, Some(Phase::Disconnected { .. })), "{phase:?}");
            assert!(stale(&mut driver, &root), "drawn from the cache");
            let shot = driver.capture();
            for id in [row("p_0000000a"), row(w[0]), row(w[1]), format!("tabs.tab:{}", t[0])] {
                assert!(shot.has_id(&id), "{id} from the snapshot");
            }
            for key in w {
                shot.assert_absent(&part("git", key));
            }
            assert_eq!(
                std::fs::read(dir.join("envs/native.json")).ok(),
                Some(before),
                "not rewritten"
            );
            if shot.backend.has_pixels() {
                let spec = Spec::get();
                let name = shot.bounds_of(&part("name", w[0]));
                assert!(
                    !has_ink(&shot, name, spec.color("fg")) && !has_ink(&shot, name, spec.color("fg_strong")),
                    "dimmed, never fg"
                );
            }
        },
    );
}

/// `New worktree` without a connection cannot ask for the branches: a Create says why instead of waiting for them.
#[test]
fn ac_state_25_new_worktree_without_a_connection_does_not_wait() {
    case(
        "ac_state_25_new_worktree_without_a_connection_does_not_wait",
        Some("AC-STATE-25"),
        "s-wsl-stopped",
        "interact",
        || {
            let dir = state_dir("env-snapshot-new-worktree");
            let (w, t) = (["w_000000c1", "w_000000c2"], ["t_00000021", "t_00000022", "t_00000023"]);
            seed(&dir, native_key(), lists("native", "p_0000000c", w, t));
            let (mut driver, root) = open(Backend::selected(), &dir, None);
            connect(
                &mut driver,
                &root,
                vec![spec("native", "native", Some(stopped_core(&dir)))],
            );
            driver.capture();
            driver.keys("ctrl-shift-n");
            driver.type_text("solo-fix").keys("enter");
            let (pending, error) = driver.cx.update(|cx| {
                let view = root.read(cx).palette().expect("palette open");
                let palette = view.read(cx).palette();
                (palette.branches_pending(), palette.error().map(str::to_owned))
            });
            assert!(!pending);
            assert_eq!(error.as_deref(), Some("native is not connected"));
        },
    );
}

/// A stopped distro's panel: its notice over its cached tree (`pkgbuilds › main`) in `muted` without git
/// counters; selecting it starts nothing.
#[test]
fn ac_state_25_stopped_distro_shows_its_cached_tree_muted() {
    case(
        "ac_state_25_stopped_distro_shows_its_cached_tree_muted",
        Some("AC-STATE-25"),
        "s-wsl-stopped",
        "probe",
        || {
            let dir = state_dir("env-snapshot-stopped-distro");
            let arch = EnvKey {
                id: "wsl:Arch".into(),
                name: "Arch".into(),
                guid: Some(ARCH_GUID.into()),
            };
            let (w, t) = (["w_000000b1", "w_000000b2"], ["t_00000011", "t_00000012", "t_00000013"]);
            seed(&dir, arch, lists("wsl:Arch", "p_0000000b", w, t));
            let distros = vec![Distro {
                name: "Arch".into(),
                state: EnvState::Stopped,
                guid: Some(ARCH_GUID.to_lowercase()),
            }];
            let (mut driver, root) = open(Backend::selected(), &dir, Some(config(distros)));
            // A launch that would succeed and leave a mark, so a start attempt cannot pass unseen.
            let marker = dir.join("arch-started");
            let arch_launch = silent("Arch", Some(&marker));
            connect(
                &mut driver,
                &root,
                vec![
                    spec("native", "native", None),
                    spec("wsl:Arch", "Arch", Some(arch_launch)),
                ],
            );
            driver.click("rail.env:wsl:Arch");
            assert_eq!(
                driver.cx.update(|cx| root.read(cx).selected_env().map(str::to_owned)),
                Some("wsl:Arch".into())
            );
            let shot = driver.capture();
            assert!(shot.has_id("panel.notice:stopped") && shot.has_id("term.banner.action:Start Arch"));
            for id in [row("p_0000000b"), row(w[0])] {
                assert!(shot.has_id(&id), "{id}: the cached tree under the notice");
            }
            shot.assert_absent(&part("git", w[0]));
            assert!(stale(&mut driver, &root));
            let bridges = driver.cx.update(|cx| root.read(cx).bridge_pids());
            assert!(
                bridges.iter().all(|(env, _)| env != "wsl:Arch"),
                "Arch never started: {bridges:?}"
            );
            assert!(!marker.exists(), "Arch's program never ran");
            if shot.backend.has_pixels() {
                let spec = Spec::get();
                let name = shot.bounds_of(&part("name", "p_0000000b"));
                assert!(has_ink(&shot, name, spec.color("muted")), "muted text");
                assert!(!has_ink(&shot, name, spec.color("fg")) && !has_ink(&shot, name, spec.color("fg_strong")));
            }
        },
    );
}

/// AC-PAL-18 through the root against a real core: the search on a tab of a stopped distro (listed from its
/// snapshot) selects the distro and asks to start it; confirming starts its core, and once its lists arrive the
/// jump is made to the chosen tab, not the distro's first one.
#[test]
fn ac_pal_18_go_to_session_in_a_stopped_distro_jumps_once_started() {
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
    let dir = state_dir("env-snapshot-goto-stopped");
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
    while active_tab(&mut driver, &root).as_deref() != Some(target.as_str()) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the jump never reached {target} (first {first}): active {:?}",
            active_tab(&mut driver, &root)
        );
        driver.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The D42 boot rule through the root (M3.A13; the decision is AC-WSL-53 in `tests/wsl_boot_policy.rs`): at start,
/// a stopped distro whose snapshot had a running agent connects (`Starting`), one with only a shell stays stopped.
#[test]
fn d42_start_connects_stopped_distros_with_live_agents_only() {
    case(
        "d42_start_connects_stopped_distros_with_live_agents_only",
        None,
        "s-wsl-stopped",
        "probe",
        || {
            let dir = state_dir("env-snapshot-boot-rule");
            let key = |name: &str| EnvKey {
                id: format!("wsl:{name}"),
                name: name.into(),
                guid: None,
            };
            let (projects, worktrees, mut tabs) = lists(
                "wsl:Arch",
                "p_0000000b",
                ["w_000000b1", "w_000000b2"],
                ["t_00000011", "t_00000012", "t_00000013"],
            );
            tabs[0].harness = Some("claude".into());
            seed(&dir, key("Arch"), (projects, worktrees, tabs));
            seed(
                &dir,
                key("Debian"),
                lists(
                    "wsl:Debian",
                    "p_0000000d",
                    ["w_000000d1", "w_000000d2"],
                    ["t_00000021", "t_00000022", "t_00000023"],
                ),
            );
            let stopped = |name: &str| Distro {
                name: name.into(),
                state: EnvState::Stopped,
                guid: None,
            };
            let (mut driver, root) = open(
                Backend::NoGpu,
                &dir,
                Some(config(vec![stopped("Arch"), stopped("Debian")])),
            );
            let launch = |label: &str| Launch {
                label: label.into(),
                ..stopped_core(&dir)
            };
            connect(
                &mut driver,
                &root,
                vec![
                    spec("native", "native", Some(stopped_core(&dir))),
                    spec("wsl:Arch", "Arch", Some(launch("Arch"))),
                    spec("wsl:Debian", "Debian", Some(launch("Debian"))),
                ],
            );
            let states: Vec<(String, EnvState)> = driver.cx.update(|cx| {
                root.read(cx)
                    .rail_envs(cx)
                    .into_iter()
                    .map(|e| (e.id, e.state))
                    .collect()
            });
            assert_eq!(
                states,
                [
                    ("native".to_owned(), EnvState::Starting),
                    ("wsl:Arch".to_owned(), EnvState::Starting),
                    ("wsl:Debian".to_owned(), EnvState::Stopped),
                ]
            );
        },
    );
}

/// AC-RAIL-19: after a restart the selected environment and, per environment, its project, worktree and the
/// worktree's visible tab come back.
#[test]
fn ac_rail_19_selection_per_environment_survives_a_restart() {
    case(
        "ac_rail_19_selection_per_environment_survives_a_restart",
        Some("AC-RAIL-19"),
        "c3-main",
        "interact",
        || {
            let dir = state_dir("env-snapshot-rail-19");
            let ubuntu = EnvKey {
                id: "wsl:Ubuntu".into(),
                name: "Ubuntu".into(),
                guid: None,
            };
            let (nw, nt) = (["w_000000a1", "w_000000a2"], ["t_00000001", "t_00000002", "t_00000003"]);
            let (uw, ut) = (["w_000000c1", "w_000000c2"], ["t_00000021", "t_00000022", "t_00000023"]);
            seed(&dir, native_key(), lists("native", "p_0000000a", nw, nt));
            seed(&dir, ubuntu, lists("wsl:Ubuntu", "p_0000000c", uw, ut));
            let distros = || {
                vec![Distro {
                    name: "Ubuntu".into(),
                    state: EnvState::Connected,
                    guid: None,
                }]
            };
            // Neither core is reachable: what shows comes from the snapshots and `ui.json` alone.
            let envs = || vec![spec("native", "native", None), spec("wsl:Ubuntu", "Ubuntu", None)];

            let (mut driver, root) = open(Backend::NoGpu, &dir, Some(config(distros())));
            connect(&mut driver, &root, envs());
            driver.click(&row(nw[1]));
            driver.click(&format!("tabs.tab:{}", nt[2]));
            assert_eq!(active_tab(&mut driver, &root).as_deref(), Some(nt[2]));
            driver.click("rail.env:wsl:Ubuntu");
            driver.click(&row(uw[1]));
            driver.click(&format!("tabs.tab:{}", ut[2]));
            driver.click(&row(uw[0]));
            assert_eq!(active_tab(&mut driver, &root).as_deref(), Some(ut[0]));
            driver.click(&row(uw[1]));
            assert_eq!(
                active_tab(&mut driver, &root).as_deref(),
                Some(ut[2]),
                "the worktree's tab"
            );
            driver.cx.update(|cx| root.update(cx, |r, cx| r.flush(cx)));
            let ui: serde_json::Value =
                serde_json::from_slice(&std::fs::read(dir.join("ui.json")).expect("ui.json")).expect("json");
            assert_eq!(ui["selected_env"].as_str(), Some("wsl:Ubuntu"));
            assert_eq!(
                ui["selection"]["native"],
                json!({"project": "p_0000000a", "worktree": nw[1], "tab_per_worktree": {nw[0]: nt[0], nw[1]: nt[2]}})
            );
            assert_eq!(ui["selection"]["wsl:Ubuntu"]["worktree"].as_str(), Some(uw[1]));
            drop(driver);

            let (mut driver, root) = open(Backend::NoGpu, &dir, Some(config(distros())));
            connect(&mut driver, &root, envs());
            assert_eq!(
                driver.cx.update(|cx| root.read(cx).selected_env().map(str::to_owned)),
                Some("wsl:Ubuntu".into())
            );
            assert_eq!(current_worktree(&mut driver, &root).as_deref(), Some(uw[1]));
            assert_eq!(active_tab(&mut driver, &root).as_deref(), Some(ut[2]));
            driver.click("rail.env:native");
            assert_eq!(current_worktree(&mut driver, &root).as_deref(), Some(nw[1]));
            assert_eq!(active_tab(&mut driver, &root).as_deref(), Some(nt[2]));
        },
    );
}

/// A connected core has listed its projects but not yet its terminals: the cached agents are old news still. None asks
/// for attention or is counted, and a jump to a tab waits for the list that says whether the tab exists.
#[test]
fn cached_agents_are_old_news_until_the_terminals_are_listed() {
    case(
        "cached_agents_are_old_news_until_the_terminals_are_listed",
        None,
        "c3-main",
        "interact",
        || {
            let dir = state_dir("env-snapshot-terminals-late");
            let (w, t) = (["w_000000a1", "w_000000a2"], ["t_00000001", "t_00000002", "t_00000003"]);
            let (projects, worktrees, mut tabs) = lists("native", "p_0000000a", w, t);
            let state = |state: &str| {
                serde_json::from_value(json!({"word": state, "state": state, "seq": 1, "since_ms": 1})).expect("status")
            };
            tabs[1].harness = Some("claude".into());
            tabs[1].status = Some(state("blocked"));
            seed(&dir, native_key(), (projects, worktrees, tabs.clone()));
            let (mut driver, root) = open(Backend::NoGpu, &dir, None);
            connect(
                &mut driver,
                &root,
                vec![spec("native", "native", Some(silent("native", None)))],
            );
            let send = |driver: &mut Driver, items: Vec<Item>| {
                driver
                    .cx
                    .update(|cx| root.update(cx, |root, _| items.into_iter().for_each(|item| root.deliver(0, item))));
                driver.cx.run_until_parked();
            };
            let ok = |id, value| {
                Item::Msg(DaemonMsg::Response(Response {
                    id,
                    reply: Reply::Ok(value),
                }))
            };
            let row = format!("panel.attention.row:{}", t[1]);
            let blocked = |driver: &mut Driver| driver.cx.update(|cx| root.read(cx).rail_envs(cx)[0].blocked);

            // Asked for while the core still starts: the jump waits.
            driver.keys("ctrl-shift-o");
            driver.type_text(&format!("tab {}", t[2]));
            driver.keys("enter");
            assert_eq!(active_tab(&mut driver, &root).as_deref(), Some(t[0]));

            let Handshake::Welcome(welcome) = welcome(Persistence::Durable, false) else {
                unreachable!("a welcome")
            };
            let build = Item::Build(welcome.build.clone());
            send(&mut driver, vec![build, Item::Msg(DaemonMsg::Welcome(welcome))]);
            // The third request is `events.subscribe` (after `core.settings` and `display.set`), the fourth the list.
            send(&mut driver, vec![ok(3, json!({"seq": 0}))]);
            let project = EventBody::Upsert {
                kind: RecordKind::Project,
                value: json!(project("native", "p_0000000a", "renamed")),
            };
            send(
                &mut driver,
                vec![Item::Msg(DaemonMsg::Event(Event { seq: 1, body: project }))],
            );
            assert!(!stale(&mut driver, &root), "the tree is the core's");
            assert!(!driver.capture().has_id(&row), "an old result asks for nothing");
            assert_eq!(blocked(&mut driver), 0);
            assert_eq!(active_tab(&mut driver, &root).as_deref(), Some(t[0]), "the jump waits");

            send(&mut driver, vec![ok(4, json!(tabs))]);
            assert!(driver.capture().has_id(&row), "the core says it is blocked");
            assert_eq!(blocked(&mut driver), 1);
            assert_eq!(
                active_tab(&mut driver, &root).as_deref(),
                Some(t[2]),
                "the jump is made"
            );
        },
    );
}

/// A distro renamed while its newest state is not on disk yet: the new name goes on with that state, in the one file of
/// the registration.
#[test]
fn a_renamed_distro_keeps_what_was_not_written_yet() {
    case(
        "a_renamed_distro_keeps_what_was_not_written_yet",
        None,
        "s-wsl-stopped",
        "interact",
        || {
            let dir = state_dir("env-snapshot-rename");
            let key = |name: &str| EnvKey {
                id: format!("wsl:{name}"),
                name: name.into(),
                guid: Some(ARCH_GUID.into()),
            };
            let (w, t) = (["w_000000b1", "w_000000b2"], ["t_00000011", "t_00000012", "t_00000013"]);
            let (projects, worktrees, tabs) = lists("wsl:Arch", "p_0000000b", w, t);
            let mut renamed = tabs[0].clone();
            seed(&dir, key("Arch"), (projects, worktrees, tabs));
            let mut config = config(vec![Distro {
                name: "Arch".into(),
                state: EnvState::Connected,
                guid: Some(ARCH_GUID.into()),
            }]);
            config.set_distro_query(std::sync::Arc::new(|| Some(Vec::new())));
            let (mut driver, root) = open(Backend::NoGpu, &dir, Some(config));
            connect(
                &mut driver,
                &root,
                vec![
                    spec("native", "native", None),
                    spec("wsl:Arch", "Arch", Some(silent("Arch", None))),
                ],
            );
            renamed.title = "newest".into();
            let upsert = Item::Msg(DaemonMsg::Event(Event {
                seq: 1,
                body: EventBody::Upsert {
                    kind: RecordKind::Terminal,
                    value: json!(renamed),
                },
            }));
            driver
                .cx
                .update(|cx| root.update(cx, |root, _| root.deliver(1, upsert)));
            driver.cx.run_until_parked();
            let now = vec![Registered {
                name: "Arch-Work".into(),
                guid: ARCH_GUID.into(),
                setting_up: false,
            }];
            driver
                .cx
                .update(|cx| root.update(cx, |root, cx| root.distros_registered(now, cx)));
            driver.cx.run_until_parked();

            driver.click("rail.env:wsl:Arch-Work");
            let shown = driver.cx.update(|cx| root.read(cx).terminals()[0].title.clone());
            assert_eq!(shown, "newest", "shown under the new name");
            let file = dir.join(key("Arch").relative().expect("a file"));
            let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(file).expect("written")).expect("json");
            assert_eq!(
                (&doc["name"], &doc["tabs"][0]["title"]),
                (&json!("Arch-Work"), &json!("newest"))
            );
        },
    );
}
