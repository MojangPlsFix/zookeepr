//! M2.U2 palette modes (TEST-PLAN §M2.U2; mockups f3-palette, f3-new-worktree, f3-reuse):
//! - through a host playing the root dispatcher: the command palette's worktree jump rows and group headings
//!   (AC-PAL-08, AC-PAL-09), the `New worktree ›` and `from ›` steps (AC-PAL-03, AC-PAL-14, AC-WT-01–04, AC-WT-06),
//!   the new-tab chooser (AC-TABS-21, AC-PAL-14) and the add-project completions (AC-STATE-24);
//! - through the real `RootView` against a REAL core: every listed palette row runs, `fs.complete` fills the
//!   add-project step, a worktree jump and the search change the current project, `Ctrl+Shift+N` opens the
//!   new-worktree step.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "span lists (mono, muted, matched) often hold one range"
)]

use std::collections::BTreeMap;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
};
use zookeepr_app::{
    ui::{
        actions::{self, chord_from_keystroke},
        palette::{PaletteEvent, PaletteView},
        test_ids::ui_id,
        text_input::bind_keys,
        theme,
    },
    vm::{
        jump,
        keymap::{DEFAULT_KEYS, Focus, Keymap, Route, dispatch},
        new_worktree::{Branch, Checkout, Command, Source},
        palette::{Mode, Outcome, Palette, Step},
        status::TreeStatus,
        tabs::{ChooserEntry, Harness, TabStatus},
    },
};
use zookeepr_proto::model::{EnvId, EnvPath, Project, ProjectKind, ProjectView, Worktree};

use crate::harness::{
    Backend, Scenario, Spec, case,
    render::{Driver, new_context},
    scenario::Fixture,
};

pub(crate) mod through_core;
mod wt;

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
        cx.subscribe_in(
            &view,
            window,
            |this, view, event: &PaletteEvent, window, cx| match event {
                PaletteEvent::Complete(prefix) => {
                    this.asked.push(prefix.clone());
                    let paths = (this.fs)(prefix);
                    view.update(cx, |view, cx| view.complete(prefix, &paths, cx));
                }
                // Asked of a real core only (`through_core/clone.rs`).
                PaletteEvent::Clone(_) => {}
                PaletteEvent::Clicked(_, outcome) => this.closing(outcome.clone(), window, cx),
            },
        )
        .detach();
        view.update(cx, |view, cx| view.prefill(select, window, cx));
        // As the root does when the add-project step opens: the empty field asks for home's folders.
        view.update(cx, |view, cx| view.request_completion(cx));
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
        let outcome = view.update(cx, |view, cx| view.handle_key(key, window, cx));
        self.closing(outcome, window, cx);
        cx.stop_propagation();
    }

    /// A key's or click's outcome: a closing one ends the palette and is recorded.
    fn closing(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        match outcome {
            Outcome::Stay | Outcome::Fill(_) => {}
            outcome => {
                self.palette = None;
                window.focus(&self.terminal, cx);
                self.outcomes.push(outcome);
                cx.notify();
            }
        }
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
        config: String::new(),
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
            waits_for: None,
            order: 0,
            worktrees: Vec::new(),
        },
    }
}

fn worktree(id: &str, project: &str, name: &str, branch: &str, main: bool) -> Worktree {
    Worktree {
        hidden: false,
        style: Default::default(),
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
            // f3-palette's `[working] Login rework`: the tree's roll-up glyph leads the jump row.
            let status = TreeStatus::new(
                &worktrees,
                [("/home/u/src/Login rework", Some(TabStatus::Working), None)],
            );
            let mut items = actions::command_items(&Keymap::defaults(), &|_| true);
            items.extend(jump::worktree_items(&projects, &worktrees, &status));
            let mut t = open(Palette::open(Mode::Commands, items), false, no_paths);
            // One kind: no headings (AC-PAL-08).
            t.driver.type_text("previous");
            assert_eq!(
                t.rows(),
                [
                    "tab.prev",
                    "worktree.prev",
                    "change.prev",
                    "comment.prev",
                    "scroll.prompt_prev"
                ]
            );
            assert!(t.driver.capture().ids_matching("palette.group:").is_empty());
            t.driver
                .keys("backspace backspace backspace backspace backspace backspace backspace backspace");
            t.driver.type_text("work");
            let rows = t.rows();
            let wt = format!("wt:{LOGIN}");
            assert_eq!(
                rows,
                [
                    "worktree.create",
                    "worktree.next",
                    "worktree.prev",
                    "worktree.rename",
                    "worktree.move",
                    "worktree.remove",
                    "worktree.copy_path",
                    "worktree.copy_branch",
                    "worktree.move_up",
                    "worktree.move_down",
                    "tab.to_worktree",
                    wt.as_str(),
                ],
                "AC-PAL-09: the actions, then the jump row"
            );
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
            // The jump row: one line after its status glyph, the project as right-aligned end text.
            shot.assert_height(&format!("palette.row:{wt}"), metric("row_height"));
            shot.assert_inside(&format!("palette.row.status:{wt}"), &format!("palette.row:{wt}"));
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
            path: Some(path.into()),
        })
    };
    let branch = |name: &str, remote: bool, checkout, end: Option<&str>| Branch {
        name: name.into(),
        remote,
        checkout,
        end: end.map(Into::into),
        behind: None,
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
                    on_path: ["shell", "claude", "codex", "omp"].contains(&harness.id()),
                })
                .collect();
            let mut palette = Palette::open(
                Mode::Pick("New tab"),
                jump::harness_items(&entries, &Keymap::defaults()),
            );
            palette.select(&jump::harness_key(Harness::Claude));
            let mut t = open(palette, false, no_paths);
            assert_eq!(
                t.rows(),
                ["harness:shell", "harness:claude", "harness:codex", "harness:omp"],
                "the others are not on PATH: no row"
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

/// AC-TABS-31, 47: OpenCode and Copilot are the last rows, with marks of their own and no shortcut until the user
/// gives them one.
#[test]
fn ac_tabs_31_agents_without_a_shortcut_in_the_chooser() {
    case(
        "ac_tabs_31_agents_without_a_shortcut_in_the_chooser",
        Some("AC-TABS-31"),
        "s-new-tab-chooser",
        "layout, interact",
        || {
            let entries: Vec<ChooserEntry> = Harness::ALL
                .into_iter()
                .map(|harness| ChooserEntry { harness, on_path: true })
                .collect();
            let keymap = Keymap::defaults();
            let rows = ["harness:opencode", "harness:copilot"];
            for (row, action) in rows.into_iter().zip(["tab.new_opencode", "tab.new_copilot"]) {
                let chord = format!("palette.row.chord:{row}");
                let mut palette = Palette::open(Mode::Pick("New tab"), jump::harness_items(&entries, &keymap));
                palette.select(row);
                let mut t = open(palette, false, no_paths);
                assert!(t.rows().ends_with(&rows.map(str::to_owned)));
                let shot = t.driver.capture();
                assert!(shot.has_id("palette.row.chord:harness:pi") && !shot.has_id(&chord));
                t.driver.keys("enter");
                assert_eq!(t.outcomes(), [Outcome::Run(row.into())]);

                let keys = BTreeMap::from([(action.to_owned(), "Ctrl+Shift+6".to_owned())]);
                let (bound, warnings) = Keymap::from_config(&keys, DEFAULT_KEYS.iter().map(|(id, _)| *id));
                assert!(warnings.is_empty(), "{warnings:?}");
                let mut t = open(
                    Palette::open(Mode::Pick("New tab"), jump::harness_items(&entries, &bound)),
                    false,
                    no_paths,
                );
                assert!(t.driver.capture().has_id(&chord));
            }
        },
    );
}

#[test]
fn ac_tabs_32_golden_s_opencode() {
    case(
        "ac_tabs_32_golden_s_opencode",
        Some("AC-TABS-32"),
        "s-opencode",
        "golden",
        || {
            Scenario::new("s-opencode").render().golden();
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

/// What a daemon whose home holds `docs`, `src` (with `app`) and `test` answers for the typed text, spelled as
/// typed: a bare name or relative path and `~/…` start at home, an empty field lists home.
fn home_paths(prefix: &str) -> Vec<String> {
    let found: &[&str] = match prefix {
        "" => &["docs", "src", "test"],
        "te" | "test" => &["test"],
        "src/" => &["src/app"],
        "~/" => &["~/docs", "~/src", "~/test"],
        "~/s" => &["~/src"],
        _ => &[],
    };
    found.iter().map(|p| (*p).to_owned()).collect()
}

fn open_add_project(fs: fn(&str) -> Vec<String>) -> Opened {
    open(Palette::text(Step::AddProject, ""), false, fs)
}

fn last_asked(t: &mut Opened) -> Option<String> {
    t.read(|h, _| h.asked.last().cloned())
}

fn query(t: &mut Opened) -> Option<String> {
    t.palette().map(|p| p.query().to_owned())
}

/// AC-STATE-24, a plain name: the empty field lists the home folders, `test` is asked for as typed (the daemon
/// resolves it against home), answered with the folder, and Enter adds it as typed.
#[test]
fn ac_state_24_plain_name_resolves_at_home() {
    case(
        "ac_state_24_plain_name_resolves_at_home",
        Some("AC-STATE-24"),
        "f3-empty",
        "interact",
        || {
            let mut t = open_add_project(home_paths);
            assert_eq!(t.read(|h, _| h.asked.clone()), [""], "asked once the step opened");
            assert_eq!(t.rows(), ["path:docs", "path:src", "path:test"]);
            t.driver.type_text("test");
            assert_eq!(last_asked(&mut t).as_deref(), Some("test"));
            assert_eq!(t.rows(), ["path:test"]);
            t.driver.keys("enter");
            assert_eq!(t.outcomes(), [Outcome::Submit("test".into())]);
        },
    );
}

/// AC-STATE-24, a relative folder from the home list: ↓ Enter takes it into the field, ready for its children.
#[test]
fn ac_state_24_relative_folder_descends() {
    case(
        "ac_state_24_relative_folder_descends",
        Some("AC-STATE-24"),
        "f3-empty",
        "interact",
        || {
            let mut t = open_add_project(home_paths);
            t.driver.keys("down down enter");
            assert_eq!(query(&mut t).as_deref(), Some("src/"));
            assert_eq!(last_asked(&mut t).as_deref(), Some("src/"));
            assert_eq!(t.rows(), ["path:src/app"]);
        },
    );
}

/// AC-STATE-24, `~/`: the home's folders spelled with the `~/` that was typed; clearing the field lists home again.
#[test]
fn ac_state_24_tilde_paths() {
    case(
        "ac_state_24_tilde_paths",
        Some("AC-STATE-24"),
        "f3-empty",
        "interact",
        || {
            let mut t = open_add_project(home_paths);
            t.driver.type_text("~/");
            assert_eq!(last_asked(&mut t).as_deref(), Some("~/"));
            assert_eq!(t.rows(), ["path:~/docs", "path:~/src", "path:~/test"]);
            t.driver.type_text("s");
            assert_eq!(t.rows(), ["path:~/src"]);
            t.driver.keys("down enter");
            assert_eq!(query(&mut t).as_deref(), Some("~/src/"));
            t.driver.keys("ctrl-a backspace");
            assert_eq!(last_asked(&mut t).as_deref(), Some(""));
            assert_eq!(t.rows(), ["path:docs", "path:src", "path:test"]);
        },
    );
}
