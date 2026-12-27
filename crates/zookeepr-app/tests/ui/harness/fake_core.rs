//! FakeCore (TEST-PLAN §2.3): feeds a scenario's fixture state into the real `RootView`.
//!
//! What a real core can hold is held by a REAL one: per data base (`fixtures/base-*.toml`; a busy one gets several
//! copies, [`pool`]) the harness starts one `zookeepr` core per connected `[[env]]`, each under its own temp
//! `ZOOKEEPR_HOME` and fake `HOME`, and seeds that
//! environment through the wire as a user would. A git project is a real repository ([`git_fixture`]): its main
//! checkout, its linked worktrees, and each worktree's dirty/ahead/behind state as real commits against an
//! upstream, added with `project.add`; the core lists its worktrees from `git worktree list --porcelain` and their
//! counters from `git status`. Icons and colours (`project.rename`), groups (`group.create`, `worktree.move`), aliases
//! (`worktree.rename`) and the fixture's order (`worktree.update`) follow. Every worktree's tabs open in it
//! (`terminal.new` with the fixture title); each runs `zk-emit --screen`, which prints its screen
//! (`fixtures/screens/<screen>.vt`) and prints it again after every resize, the way a full-screen program redraws,
//! so the attach repaint and every resize show the fixture text through the app's real protocol, attach and mirror
//! code, over a PTY on Linux and ConPTY on Windows. Each core runs on the virtual clock (`test-hooks`), moved to
//! each tab's `since` before the tab reports its status and to `[clock] now` once seeded, so ages read as in
//! FIXTURES. The core lives as long as the test process: a reaper blocked on a pipe that only this process holds
//! open stops it, its PTY holders included, once the process is gone.
//!
//! Fixture ids (`p_zookeepr`, `w_ui_mockups`, `g_experiments`) map to the core's ids ([`real_id`]): `p_`/`w_` and
//! eight hex digits, and `<project id>/<name>` for a group (D31: groups are keyed by name).
//!
//! The scene's root starts as the fixture's `ui.json` and `config.toml` have it ([`envs::prepare`]): the rail's
//! environment order and selection, and the discovered distros. A scenario on `app-root` connects that root to every
//! environment ([`connect`]): the connected ones to their cores, a stopped one to none. The fixture's folded projects
//! and groups are restored, the fixture's current worktree is opened once listed, and [`settle`] waits until the app
//! shows the seeded state; one app per copy is connected at a time, so attaches and resizes never interleave. The
//! usage readings, dated at the fixtures' clock, then arrive as the core's `usage.changed` ([`show_usage`]).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use gpui::Entity;
use serde_json::{Value, json};
use zookeepr_app::{
    conn::{Item, Launch},
    ui::root::RootView,
    vm::{conn_state::Phase, rail::EnvState, skills::Body},
};
use zookeepr_proto::msg::Settings;

use super::{render::Driver, test_bin, test_home, ui_dir};

mod client;
mod envs;
mod extra;
pub use extra::Extra;
mod pool;
mod quiet;
mod seed;
mod setup;
mod start;

pub use client::Client;
pub use envs::{config, config_over, config_with, prepare};
use pool::{AppTurn, copy_of};
pub use setup::rows as setup_rows;

/// Deadline for core start-up, each seeding request and the app's first paint: generous, it only bounds a failure
/// (a Windows `git worktree list` under the suite's load takes seconds).
const PATIENCE: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(5);
/// Polls in a row that must see the same screen before a capture (a redraw is one write, but may be in flight).
const STABLE_POLLS: usize = 3;

/// The argv of a tab whose shell runs `zk-emit --screen <screen>` in front as `child`: a copy (Windows) or link
/// (Unix) of `zk-emit` named `child` under `<home>/bin`. On Unix the shell turns job control on (`set -m`), so
/// the child is the terminal's foreground process group; on Windows the core picks the shell's newest child.
fn child_argv(home: &Path, emit: &Path, child: &str, screen: &Path) -> Value {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap_or_else(|e| panic!("create {}: {e}", bin.display()));
    let exe = bin.join(format!("{child}{}", std::env::consts::EXE_SUFFIX));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(emit, &exe).unwrap_or_else(|e| panic!("link {}: {e}", exe.display()));
        json!(["/bin/sh", "-c", "set -m; \"$0\" --screen \"$1\"", exe, screen])
    }
    #[cfg(windows)]
    {
        std::fs::copy(emit, &exe).unwrap_or_else(|e| panic!("copy {}: {e}", exe.display()));
        json!(["cmd.exe", "/d", "/c", exe, "--screen", screen])
    }
}

/// A FakeCore key: a data base (`base-c3`), or a data base plus the scenario whose `[[delta]]` edits it carries
/// (`base-c3~s-long-names`, [`super::scenario::Fixture::core_key`]).
fn split_key(key: &str) -> (&str, Option<&str>) {
    match key.split_once('~') {
        Some((base, scenario)) => (base, Some(scenario)),
        None => (key, None),
    }
}

/// The tables of a data base that `[[delta]]` edits address by `id`.
const DELTA_TABLES: [&str; 4] = ["project", "group", "worktree", "tab"];

/// One FIXTURES §1 `[[delta]]` on a data base: `op = "set"` merges `fields` into the record with `id`; `op =
/// "insert"` appends `fields` (which carry the new `id`) to the array `table`; `op = "remove"` drops the record
/// with `id`.
fn apply_delta(base: &mut toml::Table, delta: &toml::Table, owner: &str) {
    let text = |key: &str| delta.get(key).and_then(toml::Value::as_str);
    let fields = || {
        delta
            .get("fields")
            .and_then(toml::Value::as_table)
            .cloned()
            .unwrap_or_else(|| panic!("{owner}: delta {delta} has no `fields`"))
    };
    let find = |base: &mut toml::Table, id: &str| -> Option<(String, usize)> {
        DELTA_TABLES.iter().find_map(|table| {
            let rows = base.get(*table)?.as_array()?;
            let at = rows
                .iter()
                .position(|r| r.get("id").and_then(toml::Value::as_str) == Some(id))?;
            Some((table.to_string(), at))
        })
    };
    match text("op") {
        Some("set") => {
            let id = text("id").unwrap_or_else(|| panic!("{owner}: set delta without `id`"));
            let (table, at) = find(base, id).unwrap_or_else(|| panic!("{owner}: no record {id} to set"));
            let row = base[&table].as_array_mut().and_then(|rows| rows[at].as_table_mut());
            row.unwrap_or_else(|| panic!("{owner}: {id} is not a table"))
                .extend(fields());
        }
        Some("insert") => {
            let table = text("table").unwrap_or_else(|| panic!("{owner}: insert delta without `table`"));
            assert!(DELTA_TABLES.contains(&table), "{owner}: cannot insert into {table}");
            let rows = base.entry(table).or_insert_with(|| toml::Value::Array(Vec::new()));
            rows.as_array_mut()
                .unwrap_or_else(|| panic!("{owner}: {table} is not an array"))
                .push(toml::Value::Table(fields()));
        }
        Some("remove") => {
            let id = text("id").unwrap_or_else(|| panic!("{owner}: remove delta without `id`"));
            let (table, at) = find(base, id).unwrap_or_else(|| panic!("{owner}: no record {id} to remove"));
            if let Some(rows) = base[&table].as_array_mut() {
                rows.remove(at);
            }
        }
        other => panic!("{owner}: delta op {other:?} is not set, insert or remove"),
    }
}

fn base_path(base: &str) -> PathBuf {
    ui_dir().join("fixtures").join(format!("{base}.toml"))
}

fn screen_path(screen: &str) -> PathBuf {
    ui_dir().join("fixtures/screens").join(format!("{screen}.vt"))
}

/// The printable text of a VT screen, one entry per line with trailing blanks removed: what the mirror must show.
fn screen_lines(vt: &str) -> Vec<String> {
    let mut text = String::new();
    let mut chars = vt.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // CSI: parameters and intermediates up to the final byte.
            '\x1b' if chars.peek() == Some(&'[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&c) {
                        break;
                    }
                }
            }
            // OSC (a title): up to BEL or ST.
            '\x1b' if chars.peek() == Some(&']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            // APC (a picture): up to ST.
            '\x1b' if chars.peek() == Some(&'_') => while chars.next().is_some_and(|c| c != '\\') {},
            '\r' => {}
            c => text.push(c),
        }
    }
    text.lines().map(|l| l.trim_end().to_owned()).collect()
}

/// The seeded state the app must show once connected, with the environment shown.
struct Expect {
    projects: usize,
    /// Worktrees of the environment, and how many of them carry git counters.
    worktrees: usize,
    with_status: usize,
    /// The core's id of the fixture's current worktree.
    current: Option<String>,
    /// Tabs of the current worktree.
    tabs: usize,
    /// The seeded tabs of each worktree, by the worktree the core reports for them (its path).
    worktree_tabs: HashMap<String, usize>,
    /// Tabs of the environment with an agent status.
    agents: usize,
    /// Each seeded tab's screen text by the core's tab id: the active tab must show its own.
    screens: HashMap<String, Vec<String>>,
    /// How many pictures each screen that has some draws, by the same id.
    pictures: HashMap<String, usize>,
}

/// One `[[env]]` of a data base.
struct Env {
    id: String,
    /// The name the app gives it: the distro's, or the native host's as the fixture names it (`Windows`).
    name: String,
    state: EnvState,
    /// Its seeded core, when the fixture has it connected.
    core: Option<EnvCore>,
}

/// A real core holding one environment's state.
struct EnvCore {
    /// Its `ZOOKEEPR_HOME`, which is its `HOME` too.
    home: PathBuf,
    /// Where its fake harnesses are, when the scenario has any.
    fakes: Option<PathBuf>,
    launch: Launch,
    expect: Expect,
    /// The fixture's selection in the environment (`[app] selected`): project, worktree and tab, as the core's ids.
    selection: Option<(String, String, Option<String>)>,
    /// Its worktrees with changes, by the core's ids.
    dirty: Vec<String>,
}

/// A data base's environments, the connected ones each in its own real core.
pub struct FakeCore {
    /// `[[env]]` in the fixture's order, which is the app's: native first, then the distros as discovered.
    envs: Vec<Env>,
    /// `[app] selected_env`'s index in `envs`.
    selected: usize,
    /// `[app] env_order`: the rail's order.
    env_order: Vec<String>,
    /// Folded projects and groups (`open = false`) of every environment, by their tree keys.
    collapsed: Vec<String>,
    /// Fixture id → the core's id (or a group's tree key).
    ids: HashMap<String, String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeCore {
    /// The core of `base` this case is on ([`pool`]). It is seeded and started once per process, by whichever case asks
    /// first, so outside of that case's time, also when it only wants an id.
    pub fn get(base: &str) -> Arc<FakeCore> {
        super::report::untimed(|| copy_of(base, |_| false).1.core(base))
    }

    /// The core's id of fixture id `fixture` (a group's tree key).
    pub fn id(&self, fixture: &str) -> &str {
        self.ids
            .get(fixture)
            .unwrap_or_else(|| panic!("FakeCore: no seeded {fixture}"))
    }

    /// The selected environment's core.
    fn selected_core(&self) -> &EnvCore {
        self.envs[self.selected]
            .core
            .as_ref()
            .unwrap_or_else(|| panic!("FakeCore: the selected environment has no core"))
    }

    /// The core of environment `id`, when it has one.
    fn core_of(&self, id: &str) -> Option<&EnvCore> {
        self.envs.iter().find(|e| e.id == id)?.core.as_ref()
    }

    /// Every case begins with the changed lines counted, whether or not its window or that of the case before has the
    /// focus. What is returned keeps the count until the case's own window shows the worktree.
    fn count_lines(&self) -> Option<Client> {
        let core = self.selected_core();
        let log = core.home.join("state/core.log");
        let current = core.expect.current.as_deref();
        (!core.dirty.is_empty()).then(|| Client::count_lines(&core.launch, log, &core.dirty, current))
    }
}

/// The place in the pool of the copy of `base` this case is on; a case without one joins a copy that `has` what it
/// is after, if any.
pub fn copy_with(base: &str, has: impl Fn(usize) -> bool) -> usize {
    copy_of(base, has).0
}

/// The core's id of fixture id `fixture` in base `base` (`p_zookeepr` → `p_1a2b3c4d`, `g_experiments` →
/// `p_1a2b3c4d/Experiments`), for ui ids such as `panel.tree.row:<id>`.
pub fn real_id(base: &str, fixture: &str) -> String {
    FakeCore::get(base).id(fixture).to_owned()
}

/// [`real_id`], or `None` when `fixture` is not a seeded id.
pub fn try_real_id(base: &str, fixture: &str) -> Option<String> {
    FakeCore::get(base).ids.get(fixture).cloned()
}

/// A root connected to a FakeCore; dropping it lets the next scenario of that core connect.
pub struct Connected {
    core: Arc<FakeCore>,
    root: Entity<RootView>,
    _turn: AppTurn,
}

/// Connects the scenario's root view (the window's root) to the environments of `base` and waits for its state.
pub fn connect(driver: &mut Driver, base: &str) {
    let core = FakeCore::get(base);
    // Queued behind the app connected to it.
    let turn = super::report::untimed(|| AppTurn::take(copy_of(base, |_| false).1));
    if let (_, Some(scenario)) = split_key(base) {
        super::report::untimed(|| core.reset_setup(&setup::rows(scenario)));
    }
    let counted = super::report::untimed(|| core.count_lines());
    let specs = core.specs();
    let root = driver
        .cx
        .update_window(driver.window, |view, window, cx| {
            let root = view
                .downcast::<RootView>()
                .unwrap_or_else(|_| panic!("{}: the scene's root is not a RootView", driver.scenario));
            root.update(cx, |root, cx| root.connect(specs, Settings::default(), window, cx));
            let projects = root.read(cx).projects().clone();
            projects.update(cx, |p, cx| p.set_collapsed(&core.collapsed, cx));
            root
        })
        .unwrap_or_else(|e| panic!("connect {}: {e:#}", driver.scenario));
    // The fixture's current worktree is opened once listed, as a click in the tree would.
    if let Some(current) = core.selected_core().expect.current.clone() {
        let start = Instant::now();
        loop {
            driver.frame();
            let listed = driver.cx.update(|cx| {
                let tree = root.read(cx).projects().read(cx).tree();
                tree.worktrees().iter().any(|w| w.id.as_str() == current)
            });
            if listed {
                break;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{}: {current} never listed",
                driver.scenario
            );
            std::thread::sleep(POLL);
        }
        driver
            .cx
            .update_window(driver.window, |_, window, cx| {
                root.update(cx, |root, cx| root.open_worktree(&current, window, cx));
            })
            .unwrap_or_else(|e| panic!("open {current}: {e:#}"));
    }
    driver.core = Some(Connected {
        core,
        root,
        _turn: turn,
    });
    settle(driver);
    if let Some(counter) = counted {
        await_lines(driver, counter);
    }
    show_usage(driver);
}

/// Waits until the window has the changed lines of the fixture's current worktree: the button in the strip is as wide as
/// its numbers. A refresh that came while `counter` showed another worktree took the count back, and in a window without
/// the focus, as the case's may be, nothing is counted: `counter` has it done again.
fn await_lines(driver: &mut Driver, mut counter: Client) {
    let Some(Connected { core, root, .. }) = &driver.core else {
        return;
    };
    let (root, core) = (root.clone(), core.selected_core());
    let Some(current) = core.expect.current.clone().filter(|id| core.dirty.contains(id)) else {
        return;
    };
    let start = Instant::now();
    loop {
        let shown = driver.cx.update(|cx| {
            let tree = root.read(cx).projects().read(cx).tree();
            let status = tree.worktrees().iter().find(|w| w.id.as_str() == current);
            status.is_some_and(|w| w.status.as_ref().is_some_and(|status| status.lines.is_some()))
        });
        if shown {
            return;
        }
        assert!(
            start.elapsed() < PATIENCE,
            "{}: no changed lines of {current}",
            driver.scenario
        );
        counter.show(Some(&current), true);
        counter.show(Some(&current), false);
        std::thread::sleep(POLL);
        driver.frame();
    }
}

/// The scenario's usage readings reach the app as the selected core's `usage.changed` would bring them (a core
/// without credentials has none, [`super::usage_fixture`]); after the snapshot, which would replace them.
fn show_usage(driver: &mut Driver) {
    let readings = super::usage_fixture::selected(&driver.scenario);
    if readings.is_empty() {
        return;
    }
    let Some(root) = driver.core.as_ref().map(|c| c.root.clone()) else {
        return;
    };
    driver.deliver(super::usage_fixture::changed(&readings));
    let start = Instant::now();
    loop {
        driver.frame();
        let shown = driver.cx.update(|cx| {
            root.read(cx)
                .usage_store()
                .is_some_and(|store| store.readings() == readings.as_slice())
        });
        if shown {
            return;
        }
        assert!(
            start.elapsed() < PATIENCE,
            "{}: the usage readings never reached the app",
            driver.scenario
        );
        std::thread::sleep(POLL);
    }
}

impl Driver {
    /// Queues `item` as if the core of the environment the root shows had sent it ([`RootView::deliver`]), and
    /// returns once the app's event pump took it, at the current fake time.
    ///
    /// Running until parked is not enough: the cores' reader threads push to the same inbox, and one that took the
    /// pump's waker may not have scheduled the pump yet when the scheduler parks. A push after it finds no waker
    /// (the pump is due to run), so `item` would wait for that thread, past the steps that read its effect.
    pub fn deliver(&mut self, item: Item) {
        self.deliver_batch(vec![item]);
    }

    /// [`Driver::deliver`] for items that come together.
    pub fn deliver_batch(&mut self, items: Vec<Item>) {
        let connected = self
            .core
            .as_ref()
            .unwrap_or_else(|| panic!("{}: no FakeCore to deliver from", self.scenario));
        let (root, core) = (connected.root.clone(), connected.core.clone());
        self.cx.update(|cx| {
            let env = root
                .read(cx)
                .selected_env()
                .and_then(|id| core.envs.iter().position(|e| e.id == id));
            let env = env.unwrap_or_else(|| panic!("FakeCore: the root shows no environment of its own"));
            root.update(cx, |root, _| items.into_iter().for_each(|item| root.deliver(env, item)));
        });
        let start = Instant::now();
        loop {
            self.cx.run_until_parked();
            if !self.cx.update(|cx| root.read(cx).inbox_pending()) {
                return;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{}: the app never took a delivered item",
                self.scenario
            );
            std::thread::yield_now();
        }
    }
}

/// Draws frames until the app shows the seeded state of the environment it shows: connected, every project,
/// worktree (with its git counters) and tab listed, and the visible tab's screen painted at its final size and
/// unchanged for [`STABLE_POLLS`] polls; every other environment with a core connected too. A stopped environment
/// shown waits for the others only. No-op without a FakeCore or once the window is closed (tray-only: nothing is
/// shown).
pub fn settle(driver: &mut Driver) {
    if driver.window_count() == 0 {
        return;
    }
    let Some(connected) = &driver.core else { return };
    let (root, core) = (connected.root.clone(), connected.core.clone());
    let start = Instant::now();
    let (mut last, mut stable) = (None, 0);
    loop {
        driver.frame();
        let state = driver.cx.update(|cx| {
            let r = root.read(cx);
            let env = r.selected_env().unwrap_or_default().to_owned();
            let expect = core.core_of(&env).map(|c| &c.expect);
            // The rail shows every environment that has a core as connected (the selected one included).
            let rail = r.rail_envs(cx);
            let others = rail.iter().any(|b| b.id == env)
                && rail
                    .iter()
                    .all(|b| core.core_of(&b.id).is_none() || b.state == EnvState::Connected);
            let active = r.active_tab().map(str::to_owned);
            let screen = r
                .active_tab()
                .and_then(|id| r.terminal_view(id))
                .map(|v| v.read(cx))
                .filter(|v| !v.input_held())
                .and_then(|v| v.text(200).ok());
            let drawn = (r.active_tab().and_then(|id| r.terminal_view(id))).map_or(0, |v| v.read(cx).pictures_drawn());
            let pictures = r
                .active_tab()
                .and_then(|id| expect?.pictures.get(id))
                .copied()
                .unwrap_or(0);
            let tree = r.projects().read(cx).tree();
            let worktrees = tree.worktrees();
            let with_status = worktrees.iter().filter(|w| w.status.is_some()).count();
            // An open new-worktree step is shown once `worktree.branches` answered (slower with per-call git on
            // Windows than the steps that open it).
            // A `tab.close` or quit step is decided once its `terminal.list` read answered (slower on Windows).
            let branches = r.palette().is_some_and(|p| p.read(cx).palette().branches_pending())
                || r.close_checking()
                || r.quit_reading();
            let files = r.files_hub().read(cx).files().at_rest();
            let agents = r.terminals().iter().filter(|t| t.status.is_some()).count();
            // An open Agents page has its answers: no section reading, no action in flight, the versions known.
            let skills = r.skills_page(cx).is_none_or(|page| {
                page.sections().iter().all(|s| {
                    !s.versions.asking
                        && match &s.body {
                            Body::Loading => false,
                            Body::Rows(rows) => rows.iter().all(|row| !row.busy),
                            _ => true,
                        }
                })
            });
            // The tabs of the worktree the active tab belongs to; the current worktree's before one is active.
            let want_tabs = expect.map(|expect| {
                r.active_tab()
                    .and_then(|id| r.terminals().iter().find(|t| t.id.as_str() == id))
                    .and_then(|t| expect.worktree_tabs.get(&t.worktree).copied())
                    .unwrap_or(expect.tabs)
            });
            (
                (env, others),
                r.phase(),
                (tree.projects().len(), worktrees.len(), with_status),
                (r.tab_ids(cx).len(), want_tabs, agents),
                (active, screen),
                (branches, skills && files && drawn >= pictures),
            )
        });
        let (
            (env, others),
            phase,
            (projects, worktrees, with_status),
            (tabs, want_tabs, agents),
            (active, screen),
            (branches, skills),
        ) = &state;
        let expect = core.core_of(env).map(|c| &c.expect);
        let shows_core = expect.is_none_or(|expect| {
            let listed =
                (*projects, *worktrees, *with_status) == (expect.projects, expect.worktrees, expect.with_status);
            // A tab the scenario opened itself has no fixture screen: any painted text will do. An environment
            // without tabs (`base-empty`) shows none.
            let want = active.as_ref().and_then(|id| expect.screens.get(id));
            let shown = (active.is_none() && expect.tabs == 0)
                || screen.as_deref().is_some_and(|text| {
                    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
                    want.is_none_or(|want| want.iter().all(|line| lines.contains(&line.as_str())))
                });
            *phase == Some(Phase::Connected) && listed && (Some(*tabs), *agents) == (*want_tabs, expect.agents) && shown
        });
        let ready = shows_core && *others && !*branches && *skills;
        stable = if ready && last.as_ref() == Some(screen) {
            stable + 1
        } else {
            0
        };
        if stable >= STABLE_POLLS {
            return;
        }
        last = Some(screen.clone());
        let want = |field: fn(&Expect) -> usize| expect.map_or(0, field);
        assert!(
            start.elapsed() < PATIENCE,
            "{}: FakeCore state of {env} not shown: phase {phase:?}, projects {projects}/{}, worktrees {worktrees}/{} \
             ({with_status}/{} with git status), tabs {tabs}/{want_tabs:?}, agents {agents}/{}, screen {screen:?}, \
             waiting for branches {branches}, the other environments connected {others}",
            driver.scenario,
            want(|e| e.projects),
            want(|e| e.worktrees),
            want(|e| e.with_status),
            want(|e| e.agents),
        );
        std::thread::sleep(POLL);
    }
}
