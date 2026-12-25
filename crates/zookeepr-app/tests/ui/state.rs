//! STATE area through the root (ACCEPTANCE §STATE): the f3-empty golden, a worktree without tabs, the
//! disconnected window and its reconnect against a REAL core, and the degraded and update banners from a fake
//! bridge. The `unit` criteria (AC-STATE-09, 11, 13, 17, 18) are in `src/conn/env/state_tests.rs`.
//!
//! - **Disconnected** (`s-disconnected`): the app's own core under a temp home, reached through a hard link of the
//!   `zookeepr` binary. Renaming the link away and killing the bridge is the fake bridge's EOF; every reconnect
//!   then fails to spawn until the link is back. The connection timers run on the test dispatcher's clock, so
//!   nothing reconnects until the test advances it.
//! - **Degraded / refused** (`s-degraded`, `s-update-refused`): the bridge is `zk-emit` writing the core's
//!   handshake frame, then `zk-test-block` holding the link open, as a core that answers nothing else.
//!
//! Core start-up and shell output are real IO: those waits are `untimed` (TEST-PLAN §8), polled in 10 ms steps.

use std::cell::Cell;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Entity};
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::icons::Icon;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::conn_state::{Banner, Phase};
use zookeepr_app::vm::ui_state::UiState;
use zookeepr_proto::msg::Settings;

use crate::conn::Home;
use crate::harness::{
    Backend, Scenario, Spec, case,
    ids::Rect,
    kill_pid,
    render::{Driver, Shot, new_context},
    report::untimed,
    scenario::Fixture,
    spec::Rgb,
    zookeepr_bin,
};

pub(crate) const WINDOW: (f32, f32) = (1280.0, 800.0);
pub(crate) const PATIENCE: Duration = Duration::from_secs(20);
pub(crate) const POLL: Duration = Duration::from_millis(10);
/// The banner's leading glyph lies within this many logical px of its left edge (padding + a 14 px glyph box).
pub(crate) const GLYPH_SPAN: f32 = 40.0;

pub(crate) fn copy(key: &str) -> String {
    Spec::get().raw["copy"][key]
        .as_str()
        .unwrap_or_else(|| panic!("ui-spec has no copy.{key}"))
        .to_owned()
}

fn hex_color(path: &[&str]) -> Rgb {
    let (first, rest) = path.split_first().expect("a path");
    let value = rest.iter().fold(&Spec::get().raw[*first], |v, key| &v[*key]);
    Rgb::parse(
        value
            .as_str()
            .unwrap_or_else(|| panic!("ui-spec has no {}", path.join("."))),
    )
    .unwrap_or_else(|| panic!("{}: not a colour", path.join(".")))
}

fn fixture(id: &str) -> Fixture {
    Fixture::load(id)
}

/// The root view with `env` connected, in a 1280×800 window on the selected backend.
pub(crate) struct App {
    pub(crate) driver: Driver,
    pub(crate) root: Entity<RootView>,
}

impl App {
    pub(crate) fn open(scenario: &str, env: EnvSpec) -> App {
        let backend = Backend::selected();
        let (mut cx, missing) = new_context(backend);
        cx.update(|cx| zookeepr_app::ui::text_input::bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
        let notifies = Rc::new(Cell::new(0));
        let mut root = None;
        let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), |window, cx| {
            let r = cx.new(|cx| {
                let mut root = RootView::new(UiState::default(), None, window, cx);
                root.show_layout(cx);
                root
            });
            root = Some(r.clone());
            r
        });
        let root = root.expect("root");
        cx.update_window(window, |_, window, cx| {
            root.update(cx, |root, cx| root.connect(vec![env], Settings::default(), window, cx))
        })
        .expect("connect");
        let driver = Driver::from_parts(cx, window, backend, &fixture(scenario), 1.0, WINDOW, missing, notifies);
        App { driver, root }
    }

    pub(crate) fn read<R>(&mut self, f: impl FnOnce(&RootView, &gpui::App) -> R) -> R {
        let root = self.root.clone();
        self.driver.cx.update(|cx| f(root.read(cx), cx))
    }

    pub(crate) fn phase(&mut self) -> Option<Phase> {
        self.read(|r, _| r.phase())
    }

    pub(crate) fn banner(&mut self) -> Option<Banner> {
        let root = self.root.clone();
        self.driver
            .cx
            .update_window(self.driver.window, |_, _, cx| root.update(cx, |r, cx| r.banner(cx)))
            .expect("banner")
    }

    pub(crate) fn screen(&mut self) -> String {
        self.read(|r, cx| {
            let view = r.active_tab().and_then(|id| r.terminal_view(id))?;
            view.read(cx).text(200).ok()
        })
        .unwrap_or_default()
    }

    /// Draws frames while real IO arrives until `done` holds (untimed).
    pub(crate) fn wait(&mut self, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        untimed(|| {
            let start = Instant::now();
            loop {
                self.driver.frame();
                if done(self) {
                    return;
                }
                if start.elapsed() >= PATIENCE {
                    let (phase, screen) = (self.phase(), self.screen());
                    panic!("timed out waiting for {what}: phase {phase:?}, screen {screen:?}");
                }
                std::thread::sleep(POLL);
            }
        });
    }

    /// Kills the bridges alone: the fake bridge's EOF. Never their tree: on Windows the core a `core connect`
    /// autostarted is still that bridge's child by pid, and `taskkill /T` would take the core and its terminals
    /// with it (the cores are killed by `Home` and `Lost`).
    pub(crate) fn kill_bridges(&mut self) {
        for (_, pid) in self.read(|r, _| r.bridge_pids()) {
            let mut kill = if cfg!(windows) {
                let mut c = Command::new("taskkill");
                c.args(["/F", "/PID", &pid.to_string()]);
                c
            } else {
                let mut c = Command::new("kill");
                c.args(["-9", &pid.to_string()]);
                c
            };
            let _ = kill
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }

    /// Kills the bridges with their trees: the fake bridges' `zk-test-block` children go too.
    pub(crate) fn kill_bridge_trees(&mut self) {
        for (_, pid) in self.read(|r, _| r.bridge_pids()) {
            kill_pid(pid);
        }
    }
}

/// A hard link (else a copy) of `zookeepr` beside it, so its DLLs resolve; renaming it away makes every bridge
/// spawn fail while the core it started keeps running.
pub(crate) struct Bridge {
    pub(crate) path: PathBuf,
    off: PathBuf,
}

impl Bridge {
    pub(crate) fn new() -> Bridge {
        static N: AtomicU32 = AtomicU32::new(0);
        let real = zookeepr_bin();
        let dir = real.parent().expect("bin dir");
        let name = format!(
            "zk-state-{}-{}{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed),
            std::env::consts::EXE_SUFFIX
        );
        let path = dir.join(&name);
        let off = dir.join(format!("{name}.off"));
        let _ = std::fs::remove_file(&path);
        if std::fs::hard_link(&real, &path).is_err() {
            std::fs::copy(&real, &path).unwrap_or_else(|e| panic!("copy {}: {e}", real.display()));
        }
        Bridge { path, off }
    }

    pub(crate) fn cut(&self) {
        std::fs::rename(&self.path, &self.off).unwrap_or_else(|e| panic!("rename {}: {e}", self.path.display()));
    }

    pub(crate) fn restore(&self) {
        std::fs::rename(&self.off, &self.path).unwrap_or_else(|e| panic!("rename {}: {e}", self.off.display()));
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(&self.off);
    }
}

fn spec_through(home: &Home, bridge: &Bridge) -> EnvSpec {
    let mut env = home.spec();
    if let Some(launch) = env.launch.as_mut() {
        launch.program = bridge.path.clone();
    }
    env
}

/// `s-disconnected`: connected with a tab that printed `one`, then the bridge's EOF with every reconnect
/// failing. Returns the app, the live shot before the loss and the shot after it.
pub(crate) struct Lost {
    pub(crate) app: App,
    home: Home,
    bridge: Bridge,
    live: Shot,
    pub(crate) lost: Shot,
    tab: String,
}

fn disconnected(scenario: &str) -> Lost {
    let mut home = untimed(Home::new);
    let bridge = Bridge::new();
    let mut app = App::open(scenario, spec_through(&home, &bridge));
    app.wait("the core's welcome", |a| a.phase() == Some(Phase::Connected));
    home.pids.extend(app.read(|r, _| r.core_pid()));
    crate::conn::add_work_project(&home.env());
    app.wait("the project's worktree", |a| a.read(crate::conn::has_worktree));
    let before = app.read(|r, cx| r.tab_ids(cx));
    app.driver.keys("ctrl-shift-t");
    app.wait("the new tab", |a| {
        a.read(|r, _| r.active_tab().is_some_and(|id| !before.iter().any(|b| b == id)))
    });
    app.driver.type_text("echo one").keys("enter");
    app.wait("`one` on screen", |a| a.screen().lines().any(|l| l.trim() == "one"));
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned)).expect("tab");
    let live = app.driver.capture();
    bridge.cut();
    app.kill_bridges();
    app.wait("the disconnect", |a| {
        matches!(a.phase(), Some(Phase::Disconnected { .. }))
    });
    // The immediate retry fails to spawn; the next waits for the clock.
    app.driver.cx.run_until_parked();
    let lost = app.driver.capture();
    Lost {
        app,
        home,
        bridge,
        live,
        lost,
        tab,
    }
}

impl Drop for Lost {
    fn drop(&mut self) {
        // `home` then stops what it started.
        self.app.kill_bridges();
    }
}

/// The brightest channel of any pixel in `region`.
fn peak(shot: &Shot, region: Rect) -> u8 {
    let (x0, y0, x1, y1) = shot.device_rect(region);
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| shot.pixel(x, y).0.into_iter().max().unwrap_or(0))
        .max()
        .unwrap_or(0)
}

fn has_ink(shot: &Shot, region: Rect, token: Rgb) -> bool {
    let (x0, y0, x1, y1) = shot.device_rect(region);
    (y0..y1).any(|y| (x0..x1).any(|x| shot.pixel(x, y).max_channel_delta(token) <= 8))
}

/// Pixels of `region` whose channels spread more than `limits.chroma_neutral_max` (hued).
pub(crate) fn hued(shot: &Shot, region: Rect) -> Vec<(u32, u32)> {
    let limit = Spec::get().raw["limits"]["chroma_neutral_max"]
        .as_integer()
        .expect("limits.chroma_neutral_max") as u8;
    let (x0, y0, x1, y1) = shot.device_rect(region);
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let [r, g, b] = shot.pixel(x, y).0;
            r.max(g).max(b) - r.min(g).min(b) > limit
        })
        .collect()
}

/// The work column below the banner: the terminal body.
fn term_body(shot: &Shot, banner: Option<&str>) -> Rect {
    let term = shot.bounds_of("term");
    let top = banner.map_or(term.y, |id| shot.bounds_of(id).bottom());
    Rect {
        x: term.x,
        y: top + 1.0,
        w: term.w,
        h: term.bottom() - top - 1.0,
    }
}

fn dimmed(before: u8, after: u8) -> bool {
    let opacity = Spec::get().raw["colors"]["disconnected_dim_opacity"]
        .as_float()
        .expect("colors.disconnected_dim_opacity");
    let want = f64::from(before) * (1.0 - opacity);
    (f64::from(after) - want).abs() <= f64::from(Spec::get().limits.probe_channel_tolerance) + 1.0
}

#[test]
fn ac_state_04_f3_empty_golden() {
    case(
        "ac_state_04_f3_empty_golden",
        Some("AC-STATE-04"),
        "f3-empty",
        "golden",
        || {
            let shot = Scenario::new("f3-empty").render();
            assert!(
                shot.has_id("panel.tree.add_project"),
                "the empty state is what the golden shows"
            );
            shot.golden();
        },
    );
}

/// Runs `zookeepr <args>` against `home`'s core; panics unless it succeeds.
pub(crate) fn cli(home: &Home, args: &[&str]) {
    let out = untimed(|| {
        Command::new(zookeepr_bin())
            .args(args)
            .env_clear()
            .envs(home.env())
            .output()
            .expect("run zookeepr")
    });
    assert!(
        out.status.success(),
        "zookeepr {args:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// AC-STATE-05: a current worktree without tabs shows only `tabs.add` in the strip and one text action `New tab`
/// in the work column, its chord in the tooltip; activating it opens a tab.
#[test]
fn ac_state_05_worktree_without_tabs_offers_new_tab() {
    case(
        "ac_state_05_worktree_without_tabs_offers_new_tab",
        Some("AC-STATE-05"),
        "s-no-tabs",
        "probe, interact",
        || {
            let mut home = untimed(Home::new);
            let mut app = App::open("s-no-tabs", home.spec());
            app.wait("the core's welcome", |a| a.phase() == Some(Phase::Connected));
            home.pids.extend(app.read(|r, _| r.core_pid()));
            let dir = home.root.join("mc-modpack");
            std::fs::create_dir_all(&dir).expect("project dir");
            cli(&home, &["project", "add", dir.to_str().expect("utf-8"), "--folder"]);
            app.wait("the project's worktree", |a| {
                a.read(|r, cx| !r.projects().read(cx).tree().worktrees().is_empty())
            });
            let worktree = app.read(|r, cx| r.projects().read(cx).tree().worktrees()[0].id.to_string());
            let root = app.root.clone();
            app.driver
                .cx
                .update_window(app.driver.window, |_, window, cx| {
                    root.update(cx, |r, cx| r.open_worktree(&worktree, window, cx))
                })
                .expect("window open");
            app.wait("the worktree is current", |a| {
                a.read(|r, cx| r.projects().read(cx).tree().selected_id() == Some(worktree.as_str()))
            });
            assert!(
                app.read(|r, cx| r.tab_ids(cx)).is_empty(),
                "the current worktree has no tabs"
            );
            let shot = app.driver.capture();
            assert!(shot.strip_tabs().is_empty(), "no tab in the strip");
            assert!(shot.has_id("tabs.add"));
            let action = shot.bounds_of("term.new_tab");
            shot.assert_inside("term.new_tab", "term");
            // The work column's free area: below the connection banner when one shows (a core started inside a
            // kill-on-close job, such as cargo's on Windows, is `degraded` and has its banner above).
            let banner = shot.ids_matching("term.banner:").first().map(|b| b.id.clone());
            let term = term_body(&shot, banner.as_deref());
            let tol = shot.layout_tolerance() + 1.0;
            assert!(
                (action.center().0 - term.center().0).abs() <= tol
                    && (action.center().1 - term.center().1).abs() <= tol,
                "centred in the work column: {action:?} in {term:?}"
            );
            let dump = app.driver.text_dump();
            let strings = dump.strings();
            assert_eq!(
                strings.iter().filter(|s| s.as_str() == "New tab").count(),
                1,
                "{strings:?}"
            );
            assert!(
                !strings.iter().any(|s| s.contains("Ctrl+")),
                "no chord painted at rest: {strings:?}"
            );
            if shot.backend.has_pixels() {
                let spec = Spec::get();
                // A text action: fg ink on bg, nothing else in the work column (no fill, no illustration).
                assert!(has_ink(&shot, action, spec.color("fg")), "fg text");
                let (ax0, ay0, ax1, ay1) = shot.device_rect(action);
                let (x0, y0, x1, y1) = shot.device_rect(term.inset(1.0));
                let stray = (y0..y1)
                    .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                    .filter(|&(x, y)| !(ax0..ax1).contains(&x) || !(ay0..ay1).contains(&y))
                    .find(|&(x, y)| shot.pixel(x, y) != spec.color("bg"));
                assert_eq!(stray, None, "nothing but the action in the work column");
            }
            app.driver.hover("term.new_tab");
            app.driver.advance(Duration::from_secs(2));
            let dump = app.driver.text_dump();
            assert!(
                dump.has(&copy("tooltip_new_tab")),
                "tooltip with the chord: {:?}",
                dump.strings()
            );
            app.driver.click("term.new_tab");
            app.wait("the new tab", |a| a.read(|r, cx| r.tab_ids(cx).len() == 1));
            app.kill_bridges();
        },
    );
}

/// AC-STATE-08: disconnected, the terminal and the panel read base × (1 − `colors.disconnected_dim_opacity`),
/// keystrokes are not sent, `term.banner:disconnected` shows `icons.disconnected` in `status.error.color` with
/// `Core disconnected, reconnecting`, and the window title is `copy.window_title_reconnecting`.
#[test]
fn ac_state_08_disconnected_dims_gates_and_titles() {
    case(
        "ac_state_08_disconnected_dims_gates_and_titles",
        Some("AC-STATE-08"),
        "s-disconnected",
        "probe, interact",
        || {
            let mut t = disconnected("s-disconnected");
            assert_eq!(t.app.banner(), Some(Banner::Disconnected));
            let banner = "term.banner:disconnected";
            assert!(t.lost.has_id(banner), "the reconnect banner");
            assert_eq!(t.app.read(|r, cx| r.title(cx)), Some(copy("window_title_reconnecting")));
            let dump = t.app.driver.text_dump();
            assert!(dump.has("Core disconnected, reconnecting"), "{:?}", dump.strings());
            assert_eq!(
                t.lost
                    .icons_in(Icon::Disconnected.path(), t.lost.bounds_of(banner))
                    .len(),
                1,
                "icons.disconnected painted in the banner"
            );
            if t.lost.backend.has_pixels() {
                let error = hex_color(&["status", "error", "color"]);
                assert!(
                    has_ink(&t.lost, t.lost.bounds_of(banner), error),
                    "the glyph in status.error.color"
                );
                let panel = t.live.bounds_of("panel");
                let (before, after) = (peak(&t.live, panel), peak(&t.lost, panel));
                assert!(dimmed(before, after), "panel content dimmed: {before} → {after}");
                let (before, after) = (
                    peak(&t.live, term_body(&t.live, None)),
                    peak(&t.lost, term_body(&t.lost, Some(banner))),
                );
                assert!(dimmed(before, after), "terminal content dimmed: {before} → {after}");
            }
        },
    );
}

#[test]
fn ac_state_08_keys_typed_while_disconnected_never_reach_the_shell() {
    case(
        "ac_state_08_keys_typed_while_disconnected_never_reach_the_shell",
        Some("AC-STATE-08"),
        "s-disconnected",
        "interact",
        || {
            let mut t = disconnected("s-disconnected");
            // Typed while disconnected: it must never reach the shell, not even after the reconnect.
            t.app.driver.type_text("echo gated").keys("enter");
            t.bridge.restore();
            t.app.driver.advance(Duration::from_secs(1));
            t.app.wait("the reconnect", |a| a.phase() == Some(Phase::Connected));
            // Keys reach the shell in order, so once a later command's output shows, a queued one would show above it.
            t.app.driver.type_text("echo after").keys("enter");
            t.app
                .wait("`after` on screen", |a| a.screen().lines().any(|l| l.trim() == "after"));
            let screen = t.app.screen();
            assert!(
                !screen.contains("gated"),
                "keys typed while disconnected were not sent: {screen:?}"
            );
        },
    );
}

/// The daemon's screen of `tab` (`zookeepr terminal read`), its non-blank lines trimmed.
fn daemon_lines(home: &Home, tab: &str) -> Vec<String> {
    let out = untimed(|| {
        Command::new(zookeepr_bin())
            .args(["terminal", "read", tab])
            .env_clear()
            .envs(home.env())
            .output()
            .expect("zookeepr terminal read")
    });
    assert!(
        out.status.success(),
        "terminal read: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("terminal read prints JSON");
    let text = ["/result/text", "/text"]
        .iter()
        .find_map(|p| value.pointer(p).and_then(serde_json::Value::as_str))
        .unwrap_or_else(|| panic!("no screen text in {value}"));
    lines(text)
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// AC-STATE-10: on reconnect the banner and dimming go and the screen is resynced: output the core's terminal
/// printed while the app was away appears, and the mirror's lines equal the core's screen.
#[test]
fn ac_state_10_reconnect_clears_the_banner_and_resyncs() {
    case(
        "ac_state_10_reconnect_clears_the_banner_and_resyncs",
        Some("AC-STATE-10"),
        "s-disconnected",
        "interact",
        || {
            let mut t = disconnected("s-disconnected");
            // Printed by the shell after the loss.
            untimed(|| {
                let out = Command::new(zookeepr_bin())
                    .args(["terminal", "send", &t.tab, "echo two"])
                    .env_clear()
                    .envs(t.home.env())
                    .output()
                    .expect("zookeepr terminal send");
                assert!(
                    out.status.success(),
                    "terminal send: {}",
                    String::from_utf8_lossy(&out.stdout)
                );
            });
            let two = |lines: &[String]| lines.iter().any(|l| l == "two");
            untimed(|| {
                let start = Instant::now();
                while !two(&daemon_lines(&t.home, &t.tab)) {
                    assert!(start.elapsed() < PATIENCE, "the core's terminal never printed `two`");
                    std::thread::sleep(POLL * 5);
                }
            });
            assert!(
                !two(&lines(&t.app.screen())),
                "the mirror stays frozen while disconnected"
            );
            t.app.driver.advance(Duration::from_secs(1));
            assert!(
                matches!(t.app.phase(), Some(Phase::Disconnected { .. })),
                "no bridge, no reconnect"
            );
            t.bridge.restore();
            t.app.driver.advance(Duration::from_secs(5));
            t.app.wait("the reconnect", |a| a.phase() == Some(Phase::Connected));
            t.app.wait("`two` resynced", |a| two(&lines(&a.screen())));
            let daemon = daemon_lines(&t.home, &t.tab);
            let mirror = lines(&t.app.screen());
            assert!(
                mirror.len() >= daemon.len() && mirror[mirror.len() - daemon.len()..] == daemon[..],
                "the mirror equals the core's screen:\nmirror {mirror:?}\ndaemon {daemon:?}"
            );
            assert_eq!(t.app.banner(), None, "the banner is gone");
            assert_eq!(t.app.read(|r, cx| r.title(cx)), Some(copy("window_title")));
            let shot = t.app.driver.capture();
            shot.assert_absent("term.banner:disconnected");
            if shot.backend.has_pixels() {
                let panel = shot.bounds_of("panel");
                assert_eq!(
                    peak(&shot, panel),
                    peak(&t.live, panel),
                    "the panel is no longer dimmed"
                );
                let term = term_body(&shot, None);
                assert!(
                    peak(&shot, term) >= peak(&t.live, term_body(&t.live, None)),
                    "the terminal is no longer dimmed"
                );
            }
        },
    );
}
