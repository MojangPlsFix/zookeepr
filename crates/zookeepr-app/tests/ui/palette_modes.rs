//! M2.U2 palette modes (TEST-PLAN §M2.U2; mockups f3-palette, f3-new-worktree, f3-reuse):
//! - through a host playing the root dispatcher: the command palette's worktree jump rows and group headings
//!   (AC-PAL-08, AC-PAL-09), the `New worktree ›` and `from ›` steps (AC-PAL-03, AC-PAL-14, AC-WT-01–04, AC-WT-06),
//!   the new-tab chooser (AC-TABS-21, AC-PAL-14), the add-project completions (AC-STATE-24) and Go to project
//!   (AC-PAL-19);
//! - through the real `RootView` against a REAL core: every listed palette row runs, `fs.complete` fills the
//!   add-project step, a worktree jump and Go to project change the current project, `Ctrl+Shift+N` opens the
//!   new-worktree step.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "span lists (mono, muted, matched) often hold one range"
)]

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
};
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::vm::ui_state::UiState;
use zookeepr_app::{
    ui::{
        actions::{self, chord_from_keystroke},
        palette::{PaletteEvent, PaletteView},
        root::RootView,
        test_ids::ui_id,
        text_input::bind_keys,
        theme,
    },
    vm::{
        jump::{self, EnvProjects, GoToProject},
        keymap::{Focus, Keymap, Route, dispatch},
        new_worktree::{Branch, Checkout, Command, Source},
        palette::{Mode, Outcome, Palette, Step},
        tabs::{ChooserEntry, Harness},
    },
};
use zookeepr_proto::model::{EnvId, EnvPath, Project, ProjectKind, ProjectView, Worktree};
use zookeepr_proto::msg::Settings;

use crate::conn::{App, Home};
use crate::harness::{
    Backend, Spec, case,
    render::{Driver, new_context},
    scenario::Fixture,
};

const WINDOW: (f32, f32) = (1280.0, 800.0);

/// The root's palette half: palette keys first, the outcome recorded, completions answered by `fs`.
struct Host {
    keymap: Keymap,
    terminal: FocusHandle,
    palette: Option<Entity<PaletteView>>,
    /// Every closing outcome.
    outcomes: Vec<Outcome>,
    /// Every `fs.complete` prefix asked.
    asked: Vec<String>,
    fs: fn(&str) -> Vec<String>,
}

impl Host {
    fn open_palette(&mut self, palette: Palette, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PaletteView::new(palette, cx));
        cx.subscribe(&view, |this, view, event: &PaletteEvent, cx| match event {
            PaletteEvent::Complete(prefix) => {
                this.asked.push(prefix.clone());
                let paths = (this.fs)(prefix);
                view.update(cx, |view, cx| view.complete(prefix, &paths, cx));
            }
        })
        .detach();
        view.update(cx, |view, cx| view.prefill(select, window, cx));
        window.focus(&view.focus_handle(cx), cx);
        self.palette = Some(view);
        cx.notify();
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chord) = chord_from_keystroke(&event.keystroke) else {
            return;
        };
        let Some(view) = self.palette.clone() else { return };
        let Route::Palette(key) = dispatch(&self.keymap, true, Focus::Field, chord) else {
            return;
        };
        match view.update(cx, |view, cx| view.handle_key(key, window, cx)) {
            Outcome::Stay | Outcome::Fill(_) => {}
            outcome => {
                self.palette = None;
                window.focus(&self.terminal, cx);
                self.outcomes.push(outcome);
            }
        }
        cx.stop_propagation();
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(theme::BG)
            .capture_key_down(cx.listener(Self::on_key))
            .child(ui_id(div().size_full().track_focus(&self.terminal), "term"))
            .children(self.palette.clone())
    }
}

struct Opened {
    driver: Driver,
    host: Entity<Host>,
}

impl Opened {
    fn read<R>(&mut self, f: impl FnOnce(&Host, &gpui::App) -> R) -> R {
        let host = self.host.clone();
        self.driver.cx.update(|cx| f(host.read(cx), cx))
    }

    fn palette(&mut self) -> Option<Palette> {
        self.read(|h, cx| h.palette.as_ref().map(|p| p.read(cx).palette().clone()))
    }

    fn rows(&mut self) -> Vec<String> {
        self.palette()
            .map(|p| p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect())
            .unwrap_or_default()
    }

    fn outcomes(&mut self) -> Vec<Outcome> {
        self.read(|h, _| h.outcomes.clone())
    }
}

fn no_paths(_: &str) -> Vec<String> {
    Vec::new()
}

/// A host window with `palette` open (its starting text prefilled, selected when `select`).
fn open(palette: Palette, select: bool, fs: fn(&str) -> Vec<String>) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let notifies = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut host = None;
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), |window, cx| {
        let terminal = cx.focus_handle();
        window.focus(&terminal, cx);
        let entity = cx.new(|_| Host {
            keymap: Keymap::defaults(),
            terminal,
            palette: None,
            outcomes: Vec::new(),
            asked: Vec::new(),
            fs,
        });
        host = Some(entity.clone());
        entity
    });
    let host = host.unwrap_or_else(|| panic!("host view was not built"));
    cx.update_window(window, |_, window, cx| {
        host.update(cx, |h, cx| h.open_palette(palette, select, window, cx))
    })
    .unwrap_or_else(|e| panic!("open palette: {e:#}"));
    let fixture = Fixture {
        id: "f3-palette".into(),
        available: "M2".into(),
        base: None,
        scene: "palette".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    driver.capture();
    Opened { driver, host }
}

fn metric(name: &str) -> f32 {
    let palette = Spec::get().raw["metrics"]["palette"]
        .as_table()
        .expect("[metrics.palette]");
    palette[name]
        .as_float()
        .or_else(|| palette[name].as_integer().map(|i| i as f32 as f64))
        .expect(name) as f32
}

fn copy(key: &str) -> String {
    Spec::get().raw["copy"][key].as_str().unwrap_or_default().to_owned()
}

fn project(id: &str, name: &str, env: EnvId) -> ProjectView {
    ProjectView {
        env,
        project: Project {
            id: id.parse().expect("project id"),
            name: name.into(),
            alias: None,
            icon: None,
            color: None,
            groups: Vec::new(),
            root: EnvPath(format!("/home/u/src/{name}")),
            kind: ProjectKind::Git,
            default_branch: Some("main".into()),
            order: 0,
            worktrees: Vec::new(),
        },
    }
}

fn worktree(id: &str, project: &str, name: &str, branch: &str, main: bool) -> Worktree {
    Worktree {
        id: id.parse().expect("worktree id"),
        project: project.parse().expect("project id"),
        env: EnvId::Wsl("Ubuntu".into()),
        name: name.into(),
        path: EnvPath(format!("/home/u/src/{name}")),
        main,
        order: 0,
        branch: Some(branch.into()),
        detached: None,
        locked: None,
        prunable: None,
        alias: None,
        group: None,
        status: None,
    }
}

const ZOOKEEPR: &str = "p_00000001";
const LOGIN: &str = "w_00000002";

/// f3-palette: query `work` lists the worktree actions under `Actions`, then `Login rework` under `Worktrees`.
#[test]
fn ac_pal_08_09_jump_rows_and_headings() {
    case(
        "ac_pal_08_09_jump_rows_and_headings",
        Some("AC-PAL-09"),
        "f3-palette",
        "unit, layout",
        || {
            let projects = [project(ZOOKEEPR, "zookeepr", EnvId::Wsl("Ubuntu".into()))];
            let worktrees = [
                worktree("w_00000001", ZOOKEEPR, "zookeepr", "main", true),
                worktree(LOGIN, ZOOKEEPR, "Login rework", "feat/login", false),
            ];
            let mut items = actions::command_items(&Keymap::defaults(), &|_| true);
            items.extend(jump::worktree_items(&projects, &worktrees));
            let mut t = open(Palette::open(Mode::Commands, items), false, no_paths);
            // One kind: no headings (AC-PAL-08).
            t.driver.type_text("previous");
            assert_eq!(t.rows(), ["tab.prev", "worktree.prev"]);
            assert!(t.driver.capture().ids_matching("palette.group:").is_empty());
            t.driver
                .keys("backspace backspace backspace backspace backspace backspace backspace backspace");
            t.driver.type_text("work");
            let rows = t.rows();
            let wt = format!("wt:{LOGIN}");
            let worktree_actions: Vec<String> = actions::ACTIONS
                .iter()
                .filter(|a| a.title.to_lowercase().contains("worktree"))
                .map(|a| a.id.to_owned())
                .collect();
            assert_eq!(rows[..worktree_actions.len()], worktree_actions[..], "{rows:?}");
            assert_eq!(
                &rows[..6],
                [
                    "worktree.create",
                    "worktree.next",
                    "worktree.prev",
                    "worktree.rename",
                    "worktree.move",
                    "worktree.remove"
                ]
            );
            assert_eq!(rows.last(), Some(&wt), "the jump row after the actions");
            let shot = t.driver.capture();
            // AC-PAL-08: both headings, the R9 heading height, above their groups.
            shot.assert_height("palette.group:actions", metric("group_heading_height"));
            shot.assert_height("palette.group:worktrees", metric("group_heading_height"));
            shot.assert_vertical_order(&[
                "palette.query",
                "palette.group:actions",
                "palette.row:worktree.create",
                "palette.group:worktrees",
                &format!("palette.row:{wt}"),
            ]);
            assert!(!shot.has_id("palette.group:choices"));
            let heading = shot.bounds_of("palette.group:actions");
            let query = shot.bounds_of("palette.query");
            let gap = metric("list_padding_y") + metric("group_heading_margin_top");
            assert!((heading.y - query.bottom() - gap).abs() < 1.0, "{heading:?} {query:?}");
            // The jump row: one line, the project as right-aligned end text.
            shot.assert_height(&format!("palette.row:{wt}"), metric("row_height"));
            let row = shot.bounds_of(&format!("palette.row:{wt}"));
            let end = shot.bounds_of(&format!("palette.row.end:{wt}"));
            assert!(
                (row.right() - metric("row_padding_x") - end.right()).abs() < 1.0,
                "{row:?} {end:?}"
            );
            // Enter on the jump row runs its key.
            let up = t.rows().iter().position(|r| *r == wt).expect("jump row");
            for _ in 0..up {
                t.driver.keys("down");
            }
            t.driver.keys("enter");
            assert_eq!(t.outcomes(), [Outcome::Run(wt.into())]);
            assert_eq!(jump::worktree_of(&format!("wt:{LOGIN}")), Some(LOGIN));
        },
    );
}

fn f3_source() -> Source {
    let checkout = |worktree: &str, alias: Option<&str>, path: &str| {
        Some(Checkout {
            worktree: worktree.into(),
            alias: alias.map(Into::into),
            path: path.into(),
        })
    };
    let branch = |name: &str, remote: bool, checkout, end: Option<&str>| Branch {
        name: name.into(),
        remote,
        checkout,
        end: end.map(Into::into),
    };
    Source {
        project: ZOOKEEPR.into(),
        root: "/home/u/src/zookeepr".into(),
        home: "/home/u".into(),
        base: Some("origin/main".into()),
        branches: vec![
            branch(
                "fix/login-firefox",
                false,
                checkout("w_00000003", None, "~/src/zookeepr.worktrees/login-firefox"),
                None,
            ),
            branch(
                "feat/login",
                false,
                checkout(LOGIN, Some("Login rework"), "~/src/zookeepr-login"),
                None,
            ),
            branch("origin/hotfix/login-fix", true, None, Some("2d")),
        ],
    }
}

/// f3-new-worktree and s-new-worktree-from: the path, two-line Create rows, branch groups, then the ref step.
#[test]
fn ac_wt_01_04_new_worktree_steps() {
    case(
        "ac_wt_01_04_new_worktree_steps",
        Some("AC-WT-02"),
        "f3-new-worktree",
        "interact, layout",
        || {
            let mut t = open(Palette::text(Step::NewWorktree(f3_source()), ""), false, no_paths);
            let p = t.palette().expect("open");
            // AC-WT-01 / AC-PAL-03: the muted path left of the query and the branch placeholder.
            assert_eq!(
                p.mode().path().as_deref(),
                Some(copy("palette_new_worktree_path").as_str())
            );
            assert_eq!(p.mode().placeholder(), copy("branch_placeholder"));
            let shot = t.driver.capture();
            assert!(shot.has_id("palette.query.path"));
            shot.assert_vertical_order(&["palette.query.path", "palette.row:branch:fix/login-firefox"]);
            t.driver.type_text("login-fix");
            assert_eq!(
                t.rows(),
                [
                    "create:login-fix",
                    "create_from:login-fix",
                    "branch:fix/login-firefox",
                    "branch:origin/hotfix/login-fix"
                ]
            );
            let shot = t.driver.capture();
            // Two-line rows for a path second line; one-line otherwise (AC-PAL-04, f3:77).
            shot.assert_height("palette.row:create:login-fix", metric("row_height_two_line"));
            shot.assert_height("palette.row:create_from:login-fix", metric("row_height"));
            shot.assert_height("palette.row:branch:fix/login-firefox", metric("row_height_two_line"));
            shot.assert_height("palette.row:branch:origin/hotfix/login-fix", metric("row_height"));
            // AC-PAL-14: one column of full-width rows.
            let rows = shot.ids_matching("palette.row:");
            let rows: Vec<_> = rows.iter().filter(|b| !b.id.contains(".end:")).collect();
            assert!(
                rows.iter()
                    .all(|b| b.bounds.x == rows[0].bounds.x && b.bounds.w == rows[0].bounds.w)
            );
            // The Create rows have no heading; the branches sit under Local and Remote (AC-PAL-08).
            assert!(shot.has_id("palette.group:local") && shot.has_id("palette.group:remote"));
            assert!(!shot.has_id("palette.group:choices"));
            // AC-WT-04: `Open worktree` and the age as end text.
            assert!(shot.has_id("palette.row.end:branch:fix/login-firefox"));
            assert!(shot.has_id("palette.row.end:branch:origin/hotfix/login-fix"));
            // `from…` opens the ref step: new path, empty query, the base first.
            t.driver.keys("down enter");
            let p = t.palette().expect("the ref step");
            assert_eq!(p.mode().path().as_deref(), Some("New worktree › login-fix › from ›"));
            assert_eq!(p.query(), "");
            assert_eq!(t.rows().first().map(String::as_str), Some("ref:origin/main"));
            assert!(t.outcomes().is_empty(), "AC-WT-06: no closing step yet");
            t.driver.type_text("hotfix");
            t.driver.keys("enter");
            assert_eq!(
                t.outcomes(),
                [Outcome::Worktree(Command::Create {
                    project: ZOOKEEPR.into(),
                    branch: "login-fix".into(),
                    from: "origin/hotfix/login-fix".into()
                })]
            );
            assert!(t.palette().is_none(), "AC-WT-06: no further step");
        },
    );
}

/// f3-reuse: a checked-out branch opens its worktree, nothing is created.
#[test]
fn f3_reuse_opens_the_existing_worktree() {
    case(
        "f3_reuse_opens_the_existing_worktree",
        Some("AC-WT-04"),
        "f3-reuse",
        "interact",
        || {
            let mut t = open(Palette::text(Step::NewWorktree(f3_source()), ""), false, no_paths);
            t.driver.type_text("feat/login");
            assert_eq!(t.rows().first().map(String::as_str), Some("branch:feat/login"));
            assert!(!t.rows().iter().any(|r| r.starts_with("create")));
            t.driver
                .capture()
                .assert_height("palette.row:branch:feat/login", metric("row_height_two_line"));
            t.driver.keys("enter");
            assert_eq!(
                t.outcomes(),
                [Outcome::Worktree(Command::Open { worktree: LOGIN.into() })]
            );
        },
    );
}

/// s-new-tab-chooser: stacked harness rows with their quick-launch chords, the last-used kind preselected.
#[test]
fn ac_tabs_21_new_tab_chooser_rows() {
    case(
        "ac_tabs_21_new_tab_chooser_rows",
        Some("AC-PAL-14"),
        "s-new-tab-chooser",
        "layout, interact",
        || {
            let entries: Vec<ChooserEntry> = Harness::ALL
                .into_iter()
                .map(|harness| ChooserEntry {
                    harness,
                    on_path: harness != Harness::Pi,
                })
                .collect();
            let mut palette = Palette::open(Mode::NewTab, jump::harness_items(&entries, &Keymap::defaults()));
            palette.select(&jump::harness_key(Harness::Claude));
            let mut t = open(palette, false, no_paths);
            assert_eq!(
                t.rows(),
                ["harness:shell", "harness:claude", "harness:codex", "harness:omp"],
                "Pi is not on PATH: no row"
            );
            let shot = t.driver.capture();
            assert!(shot.ids_matching("palette.group:").is_empty(), "AC-PAL-08");
            let first = shot.bounds_of("palette.row:harness:shell");
            for (i, key) in ["shell", "claude", "codex", "omp"].iter().enumerate() {
                let id = format!("palette.row:harness:{key}");
                shot.assert_height(&id, metric("row_height"));
                let row = shot.bounds_of(&id);
                assert_eq!((row.x, row.w), (first.x, first.w), "AC-PAL-14: one column");
                assert!(
                    (row.y - first.y - i as f32 * metric("row_height")).abs() < 1.0,
                    "{id} stacked"
                );
                assert!(shot.has_id(&format!("palette.row.chord:harness:{key}")), "{key} chord");
            }
            if shot.backend.has_pixels() {
                let claude = shot.bounds_of("palette.row:harness:claude");
                shot.probe_px((claude.x + 4.0, claude.y + 4.0), Spec::get().color("fill_selected"));
            }
            t.driver.keys("down enter");
            assert_eq!(t.outcomes(), [Outcome::Run("harness:codex".into())]);
        },
    );
}

fn src_paths(prefix: &str) -> Vec<String> {
    match prefix {
        "/src/z" => vec!["/src/zebra".into(), "/src/zookeepr".into()],
        _ => Vec::new(),
    }
}

/// AC-STATE-24: the add-project step lists `fs.complete`'s answers; ↓ Enter completes into the field, Enter adds.
#[test]
fn ac_state_24_completion_rows() {
    case(
        "ac_state_24_completion_rows",
        Some("AC-STATE-24"),
        "f3-empty",
        "interact",
        || {
            let mut t = open(Palette::text(Step::AddProject, ""), false, src_paths);
            assert!(t.driver.capture().ids_matching("palette.row:").is_empty());
            t.driver.type_text("/src/z");
            assert_eq!(t.read(|h, _| h.asked.last().cloned()).as_deref(), Some("/src/z"));
            assert_eq!(t.rows(), ["path:/src/zebra", "path:/src/zookeepr"]);
            let shot = t.driver.capture();
            shot.assert_height("palette.row:path:/src/zebra", metric("row_height"));
            assert!(shot.ids_matching("palette.group:").is_empty());
            assert_eq!(
                t.palette().and_then(|p| p.selected_index()),
                None,
                "the field is the target"
            );
            t.driver.keys("down down enter");
            assert_eq!(
                t.palette().map(|p| p.query().to_owned()).as_deref(),
                Some("/src/zookeepr/")
            );
            assert_eq!(
                t.read(|h, _| h.asked.last().cloned()).as_deref(),
                Some("/src/zookeepr/")
            );
            assert!(t.rows().is_empty());
            assert!(t.outcomes().is_empty());
            t.driver.keys("enter");
            assert_eq!(t.outcomes(), [Outcome::Submit("/src/zookeepr/".into())]);
        },
    );
}

/// s-go-to-project: every environment's projects as `<env> › <project>`; Enter picks one.
#[test]
fn ac_pal_19_go_to_project_rows() {
    case(
        "ac_pal_19_go_to_project_rows",
        Some("AC-PAL-19"),
        "s-go-to-project",
        "unit, interact",
        || {
            let native = [project("p_00000009", "mc-modpack", EnvId::Native)];
            let wsl = [
                project(ZOOKEEPR, "zookeepr", EnvId::Wsl("Ubuntu".into())),
                project("p_00000002", "herdr-app", EnvId::Wsl("Ubuntu".into())),
            ];
            let go_to = GoToProject::new(&[
                EnvProjects {
                    env: "native",
                    label: "Windows",
                    projects: &native,
                },
                EnvProjects {
                    env: "wsl:Ubuntu",
                    label: "WSL · Ubuntu",
                    projects: &wsl,
                },
            ]);
            let mut t = open(Palette::open(Mode::GoToProject, go_to.items()), false, no_paths);
            let titles: Vec<String> = t
                .palette()
                .map(|p| p.items().iter().map(|i| i.title.to_string()).collect())
                .unwrap_or_default();
            assert_eq!(
                titles,
                [
                    "Windows › mc-modpack",
                    "WSL · Ubuntu › zookeepr",
                    "WSL · Ubuntu › herdr-app"
                ]
            );
            t.driver.type_text("herdr");
            t.driver.keys("enter");
            let outcome = t.outcomes();
            let [Outcome::Run(key)] = &outcome[..] else {
                panic!("{outcome:?}");
            };
            assert_eq!(go_to.resolve(key), Some(("wsl:Ubuntu", "p_00000002")));
        },
    );
}

// -----------------------------------------------------------------------------------------------------------
// Through the real root and a real core.

fn with_root<R>(app: &mut App, f: impl FnOnce(&mut RootView, &mut Window, &mut Context<RootView>) -> R) -> R {
    let root = app.root.clone();
    let window = app.driver.window;
    let out = app
        .driver
        .cx
        .update_window(window, |_, window, cx| root.update(cx, |r, cx| f(r, window, cx)))
        .unwrap_or_else(|e| panic!("root: {e:#}"));
    app.driver.capture();
    out
}

fn palette_of(app: &mut App) -> Option<Palette> {
    app.read(|r, cx| r.palette().map(|p| p.read(cx).palette().clone()))
}

fn listed(app: &mut App) -> Vec<String> {
    palette_of(app)
        .map(|p| p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect())
        .unwrap_or_default()
}

/// Closes whatever a row opened (a palette step, a dialog) so the next row starts from the terminal.
fn dismiss(app: &mut App) {
    app.driver.keys("escape escape");
}

fn add_project(app: &mut App, dir: &std::path::Path) {
    let before = app.read(|r, cx| r.projects().read(cx).tree().projects().len());
    assert!(with_root(app, |r, w, cx| r.run_action("project.add", w, cx)));
    app.driver.type_text(&dir.to_string_lossy()).keys("enter");
    app.wait("the project", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().projects().len()) > before
    });
}

/// Main's rule for M2.U2: a palette lists an action exactly when the root runs it, so every listed row runs.
#[test]
fn every_palette_row_runs() {
    let mut home = Home::new();
    let dir = home.root.join("fakehome").join("app");
    std::fs::create_dir_all(&dir).expect("project dir");
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &dir);
    app.new_tab_and_run("echo ready", "ready");
    assert!(with_root(&mut app, |r, w, cx| r.run_action("palette.open", w, cx)));
    let rows = listed(&mut app);
    for id in ["worktree.create", "project.goto", "project.add", "tab.rename"] {
        assert!(rows.iter().any(|r| r == id), "{id} is handled and listed: {rows:?}");
    }
    assert!(
        rows.iter().any(|r| r.starts_with("wt:")),
        "the project's worktree is a jump row"
    );
    // Listed exactly when handled: an unhandled action has no row.
    for action in actions::ACTIONS.iter().filter(|a| a.id != actions::PALETTE_OPEN) {
        let handled = app.read(|r, cx| r.handles(action.id, cx));
        assert_eq!(rows.iter().any(|r| r == action.id), handled, "{}", action.id);
    }
    dismiss(&mut app);
    for id in &rows {
        assert!(with_root(&mut app, |r, w, cx| r.run_action("palette.open", w, cx)));
        assert!(
            with_root(&mut app, |r, w, cx| r.run_row(id, w, cx)),
            "row {id} has no handler"
        );
        dismiss(&mut app);
    }
    // The settings palette follows the same rule (AC-RAIL-15).
    let handled: Vec<&str> = actions::SETTINGS
        .into_iter()
        .filter(|id| app.read(|r, cx| r.handles(id, cx)))
        .collect();
    assert_eq!(handled, ["logs.open"], "without the config global only the logs folder");
}

/// AC-STATE-24 against a real core: the add-project step lists the folders `fs.complete` finds.
#[test]
fn ac_state_24_add_project_completes_through_the_core() {
    let mut home = Home::new();
    let src = home.root.join("fakehome").join("src");
    for dir in ["zookeepr", "zebra", "other"] {
        std::fs::create_dir_all(src.join(dir)).expect("dir");
    }
    std::fs::write(src.join("zoo.txt"), b"x").expect("file");
    let mut app = App::open(&home);
    app.connected(&mut home);
    assert!(with_root(&mut app, |r, w, cx| r.run_action("project.add", w, cx)));
    let src = src.to_string_lossy().into_owned();
    app.driver.type_text(&format!("{src}/z"));
    let want = [format!("path:{src}/zebra"), format!("path:{src}/zookeepr")];
    app.wait("the completions", |a| listed(a) == want);
    app.driver.keys("down down enter");
    assert_eq!(
        palette_of(&mut app).map(|p| p.query().to_owned()),
        Some(format!("{src}/zookeepr/"))
    );
    app.wait("the empty folder's completions", |a| listed(a).is_empty());
    app.driver.keys("enter");
    app.wait("the added project", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().projects().len()) == 1
    });
    assert!(palette_of(&mut app).is_none());
}

/// The jump rows and Go to project make a project current; `Ctrl+Shift+N` opens the new-worktree step for it.
#[test]
fn m2_u2_jump_go_to_project_and_new_worktree() {
    let mut home = Home::new();
    let fake = home.root.join("fakehome");
    let (alpha, beta) = (fake.join("alpha"), fake.join("beta"));
    std::fs::create_dir_all(&alpha).expect("alpha");
    std::fs::create_dir_all(&beta).expect("beta");
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &alpha);
    add_project(&mut app, &beta);
    let current = |a: &mut App| a.read(|r, cx| r.projects().read(cx).tree().selected().map(|w| w.name.clone()));
    assert_eq!(current(&mut app).as_deref(), Some("beta"));
    // The command palette's jump row.
    app.driver.keys("ctrl-shift-p").type_text("alpha");
    let rows = listed(&mut app);
    let jump = rows
        .iter()
        .position(|r| r.starts_with("wt:"))
        .expect("alpha's jump row");
    for _ in 0..jump {
        app.driver.keys("down");
    }
    app.driver.keys("enter");
    assert_eq!(current(&mut app).as_deref(), Some("alpha"));
    assert!(palette_of(&mut app).is_none());
    // Go to project.
    assert!(with_root(&mut app, |r, w, cx| r.run_action("project.goto", w, cx)));
    let titles: Vec<String> = palette_of(&mut app)
        .map(|p| p.items().iter().map(|i| i.title.to_string()).collect())
        .unwrap_or_default();
    assert_eq!(titles, ["Linux › alpha", "Linux › beta"]);
    app.driver.type_text("beta").keys("enter");
    assert_eq!(current(&mut app).as_deref(), Some("beta"));
    // AC-WT-01: the chord opens the step for the current project. A folder has no branches, so the core names no
    // base and the Create row names none either.
    app.driver.keys("ctrl-shift-n");
    let p = palette_of(&mut app).expect("the new-worktree step");
    assert_eq!(p.mode().path().as_deref(), Some("New worktree ›"));
    app.driver.type_text("login-fix");
    assert_eq!(listed(&mut app), ["create:login-fix", "create_from:login-fix"]);
    let title = palette_of(&mut app).and_then(|p| p.selected().map(|i| i.title.to_string()));
    assert_eq!(title.as_deref(), Some("Create branch login-fix"));
    // Enter is held for the base; the core has none for a folder, so the step shows its refusal.
    app.driver.keys("enter");
    app.wait("the refusal", |a| {
        palette_of(a).is_some_and(|p| p.error().is_some() && p.pending().is_none())
    });
    assert!(app.driver.capture().has_id("palette.error"));
    app.driver.keys("escape");
    assert!(palette_of(&mut app).is_none());
}

/// FlowsU3's bug: a repository without `origin` creates from the base the core names (its local default), never
/// an assumed `origin/main`; an Enter before that answer is held and runs when it arrives.
#[test]
fn new_worktree_without_a_remote_uses_the_cores_base() {
    let mut home = Home::new();
    let repo = home.root.join("fakehome").join("solo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &repo);
    // Enter at once, before `worktree.branches` answers: the Create is held, then runs from the core's base.
    app.driver.keys("ctrl-shift-n");
    app.driver.type_text("solo-fix").keys("enter");
    app.wait("the held Create to run", |a| palette_of(a).is_none());
    app.wait("the new worktree", |a| {
        a.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            tree.worktrees().iter().any(|w| w.branch.as_deref() == Some("solo-fix"))
        })
    });
}

/// A root connected to the home's real core as `native` and again as `wsl:Ubuntu` (the same core: completion and
/// add requests reach it under either id), plus `wsl:Arch`, which has no core and never connects.
fn open_envs(home: &Home) -> App {
    let backend = Backend::NoGpu;
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let notifies = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut root = None;
    let logical = (1000.0, 600.0);
    let window = Driver::open_view(&mut cx, logical, notifies.clone(), |window, cx| {
        let r = cx.new(|cx| RootView::new(UiState::default(), None, window, cx));
        root = Some(r.clone());
        r
    });
    let root = root.expect("root");
    let native = home.spec();
    let ubuntu = EnvSpec {
        id: "wsl:Ubuntu".into(),
        name: "Ubuntu".into(),
        launch: native.launch.clone(),
    };
    let arch = EnvSpec {
        id: "wsl:Arch".into(),
        name: "Arch".into(),
        launch: None,
    };
    cx.update_window(window, |_, window, cx| {
        root.update(cx, |root, cx| {
            root.connect(vec![native, ubuntu, arch], Settings::default(), window, cx)
        })
    })
    .expect("connect");
    let fixture = Fixture {
        id: "s-add-project-envs".into(),
        available: "M2".into(),
        base: None,
        scene: "app-root".into(),
        size: Some([logical.0, logical.1]),
        scales: vec![1.0],
        clock: String::new(),
        step: Vec::new(),
    };
    let driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, logical, missing, notifies);
    App { driver, root }
}

/// The `\\wsl.localhost\<distro>\…` spelling of the Linux path `path`.
fn unc(distro: &str, path: &str) -> String {
    format!(r"\\wsl.localhost\{distro}{}", path.replace('/', r"\"))
}

/// Review P3-2: a WSL UNC prefix is completed by its distro's core with the Linux path, and the rows read in the
/// typed UNC spelling.
#[test]
fn unc_prefixes_complete_in_their_distro() {
    let mut home = Home::new();
    let src = home.root.join("fakehome").join("src");
    for dir in ["zookeepr", "zebra"] {
        std::fs::create_dir_all(src.join(dir)).expect("dir");
    }
    let src = src.to_string_lossy().into_owned();
    let mut app = open_envs(&home);
    app.connected(&mut home);
    assert!(with_root(&mut app, |r, w, cx| r.run_action("project.add", w, cx)));
    let typed = unc("Ubuntu", &format!("{src}/z"));
    app.driver.type_text(&typed);
    let want = [
        format!("path:{}", unc("Ubuntu", &format!("{src}/zebra"))),
        format!("path:{}", unc("Ubuntu", &format!("{src}/zookeepr"))),
    ];
    // Until Ubuntu's link is up no request goes out: retyping the last letter asks again.
    app.wait("the distro's completions", |a| {
        let done = listed(a) == want;
        if !done {
            a.driver.keys("backspace").type_text("z");
        }
        done
    });
}

/// Review P2-2: a path whose environment is not connected is not dropped: the step reopens with the reason.
#[test]
fn add_project_to_an_unconnected_environment_says_so() {
    let mut home = Home::new();
    let mut app = open_envs(&home);
    app.connected(&mut home);
    assert!(with_root(&mut app, |r, w, cx| r.run_action("project.add", w, cx)));
    let path = unc("Arch", "/home/u/app");
    app.driver.type_text(&path).keys("enter");
    let p = palette_of(&mut app).expect("the step reopens");
    assert_eq!(p.mode(), &Mode::Text(Step::AddProject));
    assert_eq!((p.query(), p.error()), (path.as_str(), Some("Arch is not connected")));
    assert!(app.driver.capture().has_id("palette.error"));
}

/// M2.U4: Go to project crosses environments: from `native`, the `wsl:Ubuntu` row selects that environment and
/// makes the project current there (AC-PAL-19, D30b).
#[test]
fn m2_u4_go_to_project_switches_environment() {
    let mut home = Home::new();
    let dir = home.root.join("fakehome").join("alpha");
    std::fs::create_dir_all(&dir).expect("alpha");
    let mut app = open_envs(&home);
    app.connected(&mut home);
    add_project(&mut app, &dir);
    let selected_env = |a: &mut App| a.read(|r, _| r.selected_env().map(str::to_owned));
    assert_eq!(selected_env(&mut app).as_deref(), Some("native"));
    // Both links list the project once Ubuntu's is up (the same core).
    let titles = |a: &mut App| -> Vec<String> {
        palette_of(a)
            .map(|p| p.items().iter().map(|i| i.title.to_string()).collect())
            .unwrap_or_default()
    };
    app.wait("alpha in both environments", |a| {
        assert!(with_root(a, |r, w, cx| r.run_action("project.goto", w, cx)));
        let found = titles(a).iter().filter(|t| t.ends_with("› alpha")).count() == 2;
        a.driver.keys("escape");
        found
    });
    assert!(with_root(&mut app, |r, w, cx| r.run_action("project.goto", w, cx)));
    let at = titles(&mut app)
        .iter()
        .position(|t| t.starts_with("WSL") && t.ends_with("› alpha"))
        .expect("the Ubuntu row");
    for _ in 0..at {
        app.driver.keys("down");
    }
    app.driver.keys("enter");
    assert!(palette_of(&mut app).is_none());
    assert_eq!(selected_env(&mut app).as_deref(), Some("wsl:Ubuntu"));
    app.wait("alpha current in Ubuntu", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().selected().map(|w| w.name.clone()))
            .as_deref()
            == Some("alpha")
    });
}

/// Runs `git` in `dir` with a fixed identity; panics on failure.
fn git(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=zk",
            "-c",
            "user.email=zk@localhost",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// M2.P9 in the new-worktree step: `worktree.branches` adds the project's other local and `origin` branches, with
/// their age, under `Local branches` and `Remote branches`.
#[test]
fn new_worktree_lists_the_cores_branches() {
    let mut home = Home::new();
    let repo = home.root.join("fakehome").join("app");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&repo, &["branch", "feat/login-sso"]);
    git(&repo, &["update-ref", "refs/remotes/origin/hotfix/login-fix", "HEAD"]);
    let mut app = App::open(&home);
    app.connected(&mut home);
    add_project(&mut app, &repo);
    app.driver.keys("ctrl-shift-n");
    app.driver.type_text("login");
    let want = [
        "create:login",
        "create_from:login",
        "branch:feat/login-sso",
        "branch:origin/hotfix/login-fix",
    ];
    app.wait("the core's branches", |a| listed(a) == want);
    let p = palette_of(&mut app).expect("the step");
    let sso = p
        .items()
        .iter()
        .find(|i| i.id == "branch:feat/login-sso")
        .expect("local row");
    assert_eq!(sso.end.as_deref(), Some("0m"), "a fresh tip, no counters");
    assert!(p.headings(), "Local and Remote branches");
}
