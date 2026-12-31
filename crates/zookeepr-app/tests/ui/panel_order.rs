//! The project tree in the user's order by dragging (AC-TREE-27), the project's name that stays on top while its rows
//! scroll by (AC-TREE-26), the list that follows what comes to the front (AC-TREE-33), and full screen (AC-KEY-19).

use crate::{
    agents::core_key,
    conn::{App, Home},
    env_switch::{FAKE, switch, two_envs},
    harness::{Scenario, case, fake_core::real_id, render::Driver, report::untimed},
    tree::row_keys,
};

/// AC-TREE-27: a project dragged below another stays there; the line shows where before it is let go, and a drag folds nothing.
#[test]
fn ac_tree_27_a_project_is_dragged_to_its_place() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let ids = ["one", "two", "three"].map(|name| {
        let dir = home.state().join(name);
        std::fs::create_dir_all(&dir).expect("a folder");
        let made = home.cli(&["project", "add", "--folder", dir.to_str().expect("UTF-8")], &[]);
        made["id"].as_str().unwrap_or_else(|| panic!("{made}")).to_owned()
    });
    let projects = |a: &mut App| {
        let mut keys = row_keys(&mut a.driver);
        keys.retain(|key| ids.contains(key));
        keys
    };
    app.wait("three projects", |a| projects(a).len() == 3);
    assert_eq!(projects(&mut app), ids);
    let rows = row_keys(&mut app.driver);

    let row = |id: &str| format!("panel.tree.row:{id}");
    let last = app.driver.layout().bounds_of(&row(rows.last().expect("rows")));
    let from = app.driver.hold(&row(&ids[0]));
    let to = (from.0, last.bottom() - 2.0);
    app.driver.drag_to((from.0, from.1 + 8.0)).drag_to(to);
    assert!(app.driver.layout().has_id("panel.tree.landing"));
    app.driver.release(to);
    app.wait("the new order", |a| {
        projects(a) == [ids[1].clone(), ids[2].clone(), ids[0].clone()]
    });
    assert_eq!(row_keys(&mut app.driver).len(), rows.len(), "nothing folded");
    let listed = home.cli(&["project", "list"], &[]);
    let order: Vec<&str> = listed
        .as_array()
        .expect("projects")
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert_eq!(order, [&ids[1], &ids[2], &ids[0]]);
}

/// AC-TREE-26 (s-panel-sections): scrolled into zookeepr's worktrees its name stands on top; a click there folds it, which shows
/// its row where it is, and at the start of the list there is no second one.
#[test]
fn ac_tree_26_the_projects_name_stays_on_top() {
    case(
        "ac_tree_26_the_projects_name_stays_on_top",
        Some("AC-TREE-26"),
        "s-panel-sections",
        "interact",
        || {
            let mut d = Scenario::new("s-panel-sections").open();
            let key = core_key("s-panel-sections");
            assert!(!d.layout().has_id("panel.tree.on_top"));
            d.wheel("panel.tree", -60.0);
            let shot = d.layout();
            let (list, name) = (shot.bounds_of("panel.tree.list"), shot.bounds_of("panel.tree.on_top"));
            assert!((list.y - name.y).abs() <= 1.0, "{name:?} on top of {list:?}");
            let before = row_keys(&mut d).len();
            d.click("panel.tree.on_top");
            assert!(row_keys(&mut d).len() < before, "folded");
            let project = format!("panel.tree.row:{}", real_id(&key, "p_zookeepr"));
            assert!(d.layout().has_id(&project));
        },
    );
}

/// The projects `p00` to `p29` in the core of `home`: their ids.
fn fill(home: &Home) -> Vec<String> {
    let add = |at: usize| {
        let dir = home.state().join(format!("p{at:02}"));
        std::fs::create_dir_all(&dir).expect("a folder");
        let made = home.cli(&["project", "add", "--folder", dir.to_str().expect("UTF-8")], &[]);
        made["id"].as_str().unwrap_or_else(|| panic!("{made}")).to_owned()
    };
    untimed(|| (0..30).map(add).collect())
}

/// More projects than the list has room for, `p00` to `p29`, and their ids.
fn many() -> (Home, App, Vec<String>) {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let ids = fill(&home);
    app.wait("the projects", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().count()) == Some(30)
    });
    (home, app, ids)
}

/// The folder of the current worktree, when its row, or the one that hides it, is in sight, clear of the name on top.
fn in_sight(app: &mut App) -> Option<String> {
    let (id, name) = app.read(|r, cx| {
        let tree = r.projects().read(cx).tree();
        let of = tree.selected().expect("a worktree");
        let at = tree.current_index().expect("a row");
        (
            tree.rows()[at].key.ui_key(),
            of.path.as_str().rsplit(['/', '\\']).next().map(str::to_owned),
        )
    });
    let shot = app.driver.layout();
    let list = shot.bounds_of("panel.tree.list");
    let row = shot
        .ids_matching("panel.tree.row:")
        .into_iter()
        .find(|row| row.id == format!("panel.tree.row:{id}"))?;
    let top = shot
        .ids_matching("panel.tree.on_top")
        .first()
        .map_or(list.y, |name| name.bounds.bottom());
    let whole = row.bounds.y >= top - 0.5 && row.bounds.bottom() <= list.bottom() + 0.5;
    name.filter(|_| whole)
}

fn first_row(app: &mut App) -> f32 {
    let shot = app.driver.layout();
    let rows = shot.ids_matching("panel.tree.row:");
    rows.iter().map(|row| row.bounds.y).fold(f32::MAX, f32::min)
}

/// AC-TREE-33: whatever brings a worktree to the front from elsewhere, its row comes into sight; one that is in sight moves
/// nothing, and neither does what happens by itself.
#[test]
fn ac_tree_33_the_list_follows_what_comes_to_the_front() {
    let (home, mut app, _) = many();
    let at = |app: &mut App, name: &str, how: &str| {
        app.wait(how, |a| {
            a.read(|r, cx| {
                let tree = r.projects().read(cx).tree();
                tree.selected().is_some_and(|w| w.path.as_str().ends_with(name))
            })
        });
        assert_eq!(in_sight(app).as_deref(), Some(name), "{how}");
    };
    app.driver.keys("ctrl-shift-o").type_text("p25").keys("enter");
    at(&mut app, "p25", "the search");
    // Back to the first one, through the end of the list.
    let next = |app: &mut App, times: usize| (0..times).for_each(|_| _ = app.driver.keys("ctrl-shift-]"));
    next(&mut app, 4);
    at(&mut app, "p29", "the next worktree");
    next(&mut app, 1);
    at(&mut app, "p00", "the first after the last");

    // In sight already: the list stays, wherever the row stands in it.
    app.driver.wheel("panel.tree", -36.0);
    let before = first_row(&mut app);
    next(&mut app, 3);
    at(&mut app, "p03", "one in sight");
    assert_eq!(first_row(&mut app), before, "nothing moved");

    // He scrolls away, and what happens by itself leaves the list there.
    app.driver.wheel("panel.tree", -600.0);
    assert_eq!(in_sight(&mut app), None);
    let away = first_row(&mut app);
    let late = home.state().join("late");
    std::fs::create_dir_all(&late).expect("a folder");
    let late = late.to_str().expect("UTF-8").to_owned();
    home.cli(&["project", "add", "--folder", &late], &[]);
    app.wait("the new project", |a| {
        a.read(|r, cx| r.projects().read(cx).tree().count()) == Some(31)
    });
    assert_eq!((in_sight(&mut app), first_row(&mut app)), (None, away));

    // The current one again, by the search; then a command that shows another.
    app.driver.keys("ctrl-shift-o").type_text("p03").keys("enter");
    at(&mut app, "p03", "the current one");
    let p20 = home.state().join("p20");
    app.cli(
        &home,
        &["terminal", "new", "--focus", "--cwd", p20.to_str().expect("UTF-8")],
    );
    at(&mut app, "p20", "a command");
    let p02 = home.state().join("p02");
    app.cli(
        &home,
        &["terminal", "new", "--focus", "--cwd", p02.to_str().expect("UTF-8")],
    );
    at(&mut app, "p02", "another command");
    app.driver.click("tabs.back");
    at(&mut app, "p20", "back");
    app.driver.click("tabs.forward");
    at(&mut app, "p02", "forward");
}

/// AC-TREE-33: the rows of another environment stand where its own worktree is in sight, not where the list was scrolled.
#[test]
fn ac_tree_33_another_environment_has_its_own_row_in_sight() {
    let (mut app, native, fake) = two_envs();
    let all = |app: &mut App| {
        app.wait("the projects", |a| {
            a.read(|r, cx| r.projects().read(cx).tree().count())
                .is_some_and(|count| count >= 30)
        });
    };
    fill(&native);
    fill(&fake);
    all(&mut app);
    // The search has those of both; the one before the first is the last one here.
    app.driver.keys("ctrl-shift-[ ctrl-shift-[ ctrl-shift-[");
    let last = in_sight(&mut app).expect("in sight");
    assert!(last.starts_with("p2"), "{last}");
    switch(&mut app, FAKE);
    all(&mut app);
    let first = in_sight(&mut app).expect("in sight");
    assert_ne!(first, last);
    app.driver.wheel("panel.tree", 9_000.0);
    switch(&mut app, "native");
    assert_eq!(in_sight(&mut app), Some(last));
}

/// AC-TREE-33: a project he adds comes into sight; a folded one stays folded, and its own row is what comes.
#[test]
fn ac_tree_33_a_new_project_comes_into_sight_and_a_folded_one_stays_folded() {
    let (home, mut app, ids) = many();
    let dir = home.state().join("added");
    std::fs::create_dir_all(&dir).expect("a folder");
    app.driver.keys("ctrl-shift-p").type_text("add project").keys("enter");
    app.driver.type_text(dir.to_str().expect("UTF-8")).keys("enter");
    app.wait("the new project", |a| {
        a.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            tree.selected().is_some_and(|w| w.path.as_str().ends_with("added"))
        })
    });
    assert_eq!(in_sight(&mut app).as_deref(), Some("added"));

    app.driver.wheel("panel.tree", 9_000.0);
    app.driver.click(&format!("panel.tree.row:{}", ids[0]));
    let folded = row_keys(&mut app.driver).len();
    app.driver.wheel("panel.tree", -9_000.0);
    app.driver.keys("ctrl-shift-o").type_text("p00").keys("enter");
    app.wait("the first", |a| {
        a.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            tree.selected().is_some_and(|w| w.path.as_str().ends_with("p00"))
        })
    });
    assert_eq!(in_sight(&mut app).as_deref(), Some("p00"), "its project's row");
    assert_eq!(row_keys(&mut app.driver).len(), folded);

    // Hidden, the panel has it in sight once it opens.
    app.driver.keys("ctrl-shift-b");
    app.driver.keys("ctrl-shift-o").type_text("p22").keys("enter");
    app.driver.keys("ctrl-shift-b");
    app.wait("the panel", |a| a.driver.layout().has_id("panel.tree.list"));
    assert_eq!(in_sight(&mut app).as_deref(), Some("p22"));
}

/// AC-KEY-19 (c3-main): F11 fills the screen and gives it back; there are no caption buttons meanwhile.
#[test]
fn ac_key_19_f11_fills_the_screen() {
    case(
        "ac_key_19_f11_fills_the_screen",
        Some("AC-KEY-19"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let full = |d: &mut Driver| {
                let full = d.cx.update_window(d.window, |_, window, _| window.is_fullscreen());
                (full.expect("window open"), d.layout().has_id("tabs.ctl:close"))
            };
            assert_eq!(full(&mut d), (false, true));
            d.keys("f11");
            assert_eq!(full(&mut d), (true, false));
            d.keys("f11");
            assert_eq!(full(&mut d), (false, true));
        },
    );
}

/// AC-TREE-33: where the sections below the list grow over the current row, it comes back into sight; one he scrolled away from
/// does not.
#[test]
fn ac_tree_33_the_row_stays_in_sight_as_the_list_shrinks() {
    let (_home, mut app, _) = many();
    let (width, height) = (1280.0, 500.0);
    crate::narrow::resize_to(&mut app.driver, (width, height));
    app.driver.keys("ctrl-shift-o").type_text("p25").keys("enter");
    app.wait("the row", |a| in_sight(a).as_deref() == Some("p25"));
    let row = |app: &mut App| {
        let id = app.read(|r, cx| {
            let tree = r.projects().read(cx).tree();
            tree.rows()[tree.current_index().expect("a row")].key.ui_key()
        });
        app.driver.layout().bounds_of(&format!("panel.tree.row:{id}"))
    };
    // It is the last whole one.
    let list = app.driver.layout().bounds_of("panel.tree.list");
    let spare = list.bottom() - row(&mut app).bottom();
    crate::narrow::resize_to(&mut app.driver, (width, height - spare - 10.0));
    app.driver.deliver_frames();
    assert_eq!(in_sight(&mut app).as_deref(), Some("p25"));
    app.driver.wheel("panel.tree", 600.0);
    assert_eq!(in_sight(&mut app), None);
    crate::narrow::resize_to(&mut app.driver, (width, height - spare - 60.0));
    app.driver.deliver_frames();
    assert_eq!(in_sight(&mut app), None, "he scrolled away");
}
