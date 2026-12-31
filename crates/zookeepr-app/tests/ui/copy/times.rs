//! COPY relative times read the fixed clock (AC-COPY-09).

use super::*;

use std::time::{Duration, UNIX_EPOCH};

use gpui::AppContext as _;
use zookeepr_app::{
    ui::{clock::WallClock, palette::PaletteView},
    vm::{
        agents::{Session, by_recency},
        palette::{Mode, Palette, PaletteItem},
        search::{item as session_item, rank},
        tabs::{Harness, TabStatus},
    },
};

use crate::harness::{
    Backend,
    render::{Driver, new_context},
    scenario::Fixture,
    ui_dir,
};

/// A painted word that is a relative time (`2m`, `1d`, `1w`).
fn is_age(word: &str) -> bool {
    word.strip_suffix(['m', 'h', 'd', 'w', 'y'])
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// The relative times painted in a frame, in paint order.
fn ages(dump: &crate::harness::text::TextDump) -> Vec<String> {
    dump.flow()
        .into_iter()
        .flat_map(|line| line.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .filter(|word| is_age(word))
        .collect()
}

/// The sessions (`vm::agents::Session`) of data base `base` (`base-c3`, `base-f3`), every environment, from its
/// projects, worktrees and tabs with the fixture's own `since`; and the base's fixed clock in Unix ms.
pub(crate) fn fixture_sessions(base: &str) -> (Vec<Session>, u64) {
    let text = std::fs::read_to_string(ui_dir().join("fixtures").join(format!("{base}.toml"))).expect("base file");
    let table: toml::Table = toml::from_str(&text).expect("base toml");
    let rows = |key: &str| table[key].as_array().cloned().unwrap_or_default();
    let field = |row: &toml::Value, key: &str| row.get(key).and_then(toml::Value::as_str).map(str::to_owned);
    let stamp = |s: &str| minutes(s).expect("an RFC 3339 stamp") as u64 * 60_000;
    let now = stamp(table["clock"]["now"].as_str().expect("[clock] now"));
    let (projects, worktrees) = (rows("project"), rows("worktree"));
    let sessions = rows("tab")
        .iter()
        .map(|tab| {
            let id = |key: &str| field(tab, key).expect("a tab field");
            let worktree = worktrees
                .iter()
                .find(|w| field(w, "id") == Some(id("worktree")))
                .expect("the tab's worktree");
            let project = projects
                .iter()
                .find(|p| field(p, "id") == field(worktree, "project"))
                .expect("the worktree's project");
            let env = field(project, "env").expect("project env");
            let status = field(tab, "status").map(|word| match word.as_str() {
                "working" => TabStatus::Working,
                "blocked" => TabStatus::Blocked,
                "done" => TabStatus::Done,
                "idle" => TabStatus::Idle,
                "error" => TabStatus::Error,
                other => panic!("{base}: unknown status {other}"),
            });
            Session {
                env_label: match env.strip_prefix("wsl:") {
                    Some(distro) => format!("WSL · {distro}"),
                    None => "Windows".to_owned(),
                },
                env,
                stale: false,
                project: field(project, "id"),
                project_name: field(project, "name"),
                worktree: field(worktree, "id"),
                worktree_name: field(worktree, "name").expect("worktree name"),
                branch: None,
                label: field(worktree, "name").expect("worktree name"),
                tab: id("id"),
                title: id("title"),
                harness: Harness::from_id(&id("harness")).expect("a harness"),
                agent: id("kind") == "agent",
                pinned: false,
                style: Default::default(),
                status,
                markable: false,
                msg: field(tab, "msg"),
                known_ms: 0,
                since_ms: field(tab, "since")
                    .or_else(|| field(tab, "last_active"))
                    .map(|since| stamp(&since)),
            }
        })
        .collect();
    (sessions, now)
}

/// Sets the app clock (`ui::clock::WallClock`, the injected clock the lists read) to `at_ms` and returns what it
/// reads.
fn fixed_now(cx: &gpui::App, at_ms: u64) -> u64 {
    assert!(
        WallClock::set_test_now(cx, UNIX_EPOCH + Duration::from_millis(at_ms)),
        "the harness runs on the test dispatcher"
    );
    WallClock::of(cx).unix_ms()
}

/// The text dump of a window painting `build`'s view alone, as the harness paints a list of the app.
fn dump_of<V: gpui::Render + 'static>(
    scenario: &str,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> gpui::Entity<V>,
) -> crate::harness::text::TextDump {
    const WINDOW: (f32, f32) = (1280.0, 800.0);
    let backend = Backend::NoGpu;
    let (mut cx, missing) = new_context(backend);
    let notifies = std::rc::Rc::new(std::cell::Cell::new(0));
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), build);
    let fixture = Fixture {
        id: scenario.into(),
        available: "M3".into(),
        base: None,
        scene: "lists".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    driver.capture();
    driver.text_dump()
}

/// AC-COPY-09: relative times read the fixed clock (`2026-12-13T14:32`). The Agents list of `c3-main` shows its
/// agents' times `2m`, `11m`, `4m`, `38m`, `2h` against their fixture `since`; the search's rows of
/// `f3-go-to-session` (query `plan`) `2m`, `6m`, for the shell `nvim docs/PLAN.md` `1d` (its `last_active`), and `25m`; `f3-reuse` paints `5d` and `1w` from the branches' commit dates. The `2d` the criterion lists
/// for `f3-reuse` is the row `origin/hotfix/login-fix` of `f3-new-worktree` (`f3-reuse`'s query does not match it).
///
/// `c3-main` is the root's (FakeCore seeds each status at its `since` on the core's clock). The search's rows
/// are fed the fixture's sessions at the fixed clock: a core stamps a shell's `last_active` itself. The branch ages
/// are the root's.
#[test]
fn ac_copy_09_a_agent_and_session_times_from_the_fixed_clock() {
    case(
        "ac_copy_09_a_agent_and_session_times_from_the_fixed_clock",
        Some("AC-COPY-09"),
        "c3-main",
        "text",
        || {
            // c3-main through the root: the Agents list in its stable order, FIXTURES C6 (Windows has no agents; the
            // Attention rows repeat two of its lines, which are shaped once).
            let age_of = |tab: &str| {
                match tab {
                    "t_update_ui_plan" => "2m",
                    "t_login_codex" => "11m",
                    "t_herdr_omp" => "4m",
                    "t_zk_codex" => "38m",
                    "t_dot_pi" => "2h",
                    other => panic!("c3-main: no expected time for {other}"),
                }
                .to_owned()
            };
            let listed = [
                "t_zk_codex",
                "t_update_ui_plan",
                "t_login_codex",
                "t_herdr_omp",
                "t_dot_pi",
            ]
            .map(age_of);
            let shot = Scenario::new("c3-main").render();
            let dump = shot.text();
            // The two that wait are shaped with Attention, before the list: the order of the rows is AC-PANEL-24's.
            let sorted = |mut times: Vec<String>| {
                times.sort();
                times
            };
            let shown = sorted(ages(dump));
            assert_eq!(shown, sorted(listed.to_vec()), "c3-main Agents list: {:?}", dump.flow());

            // f3-go-to-session: the rows the query `plan` leaves, titles first, each most recent first.
            let (sessions, now) = fixture_sessions("base-f3");
            let go_to = |now: u64| -> Vec<PaletteItem> {
                let items: Vec<PaletteItem> = by_recency(&sessions).iter().map(|s| session_item(s, now)).collect();
                rank("plan", &items).iter().map(|r| items[r.index].clone()).collect()
            };
            let titles: Vec<String> = go_to(now).iter().map(|i| i.title.to_string()).collect();
            assert_eq!(
                titles,
                [
                    "Update PLAN.md",
                    "Plan split-pane layout",
                    "nvim docs/PLAN.md",
                    "Upgrade to 1.21.4"
                ],
                "the rows of f3-go-to-session"
            );
            let dump = dump_of("f3-go-to-session", |_, cx| {
                let rows = go_to(fixed_now(cx, now));
                cx.new(|cx| PaletteView::new(Palette::open(Mode::Search, rows), cx))
            });
            assert_eq!(
                ages(&dump),
                ["2m", "6m", "1d", "25m"],
                "f3-go-to-session: {:?}",
                dump.flow()
            );
        },
    );
}

/// The relative times painted in `scenario`'s palette rows through the root (the Attention and Agents ages behind
/// the palette are the agents').
fn branch_ages(scenario: &str) -> Vec<String> {
    let mut driver = Scenario::new(scenario).open();
    let painted = ages(&driver.text_dump());
    let rows = crate::pal::palette(&mut driver).expect("the palette is open");
    rows.items()
        .iter()
        .filter_map(|item| item.end.as_deref()?.split_whitespace().last())
        .filter(|end| is_age(end) && painted.iter().any(|age| age == end))
        .map(str::to_owned)
        .collect()
}

/// AC-COPY-09 through the root: the branch rows of `f3-reuse` read `5d` and `1w`, from the branches' commit dates
/// against the fixed clock.
#[test]
fn ac_copy_09_b_f3_reuse_branch_ages() {
    case(
        "ac_copy_09_b_f3_reuse_branch_ages",
        Some("AC-COPY-09"),
        "f3-reuse",
        "text",
        || {
            assert_eq!(branch_ages("f3-reuse"), ["5d", "1w"]);
        },
    );
}

/// AC-COPY-09 through the root: `origin/hotfix/login-fix` of `f3-new-worktree` reads `2d` (the criterion lists it
/// under `f3-reuse`, whose query does not match that branch).
#[test]
fn ac_copy_09_c_f3_new_worktree_branch_age() {
    case(
        "ac_copy_09_c_f3_new_worktree_branch_age",
        Some("AC-COPY-09"),
        "f3-new-worktree",
        "text",
        || {
            assert!(branch_ages("f3-new-worktree").contains(&"2d".to_owned()));
        },
    );
}
