//! `Edit variables…` against a real core (AC-PAL-29, AC-CONFIG-24).

use crate::conn::{App, Home};
use crate::harness::{config::MemConfig, report::untimed};
use crate::narrow::resize_to;
use crate::root_wiring::through_root::config;

/// Chooses the row `id` of the open palette.
fn choose(app: &mut App, id: &str) {
    app.driver.click(&format!("palette.row:{id}"));
}

fn open(app: &mut App) {
    app.driver.keys("ctrl-shift-p").type_text("variables").keys("enter");
    assert!(app.driver.layout().has_id("palette.query.input"));
}

#[test]
fn ac_pal_29_a_variable_is_set_for_a_project_and_new_terminals_have_it() {
    let file = MemConfig::new("# mine\n[variables]\nGREETING = \"hello\"\nMY_TOKEN = \"hunter2\"\n");
    let mut home = Home::new();
    let mut app = App::open_with_config(&home, Some(config(&file, Vec::new())));
    untimed(|| app.connected(&mut home));
    app.in_project();
    let shown = |app: &mut App, text: &str| app.driver.text_dump().has(text);

    // What is in force, and whose it is; a secret is not shown.
    open(&mut app);
    assert!(shown(&mut app, "GREETING") && shown(&mut app, "hello") && shown(&mut app, "all terminals"));
    assert!(shown(&mut app, "MY_TOKEN") && shown(&mut app, "hidden") && !shown(&mut app, "hunter2"));

    // In the narrowest window the note on where values are kept still says all of it, above the rows.
    let wide = app.driver.layout().window_rect();
    resize_to(&mut app.driver, (460.0, 360.0));
    let layout = app.driver.layout();
    layout.assert_inside("palette.note", "window");
    let (note, row) = (
        layout.bounds_of("palette.note"),
        layout.bounds_of("palette.row:var:everywhere:GREETING"),
    );
    assert!(note.y + note.h <= row.y + layout.layout_tolerance(), "{note:?} {row:?}");
    resize_to(&mut app.driver, (wide.w, wide.h));

    // One that is zookeepr's own is refused where it is typed.
    choose(&mut app, "varadd:project:");
    app.driver.type_text("TERM=x").keys("enter");
    let dump = app.driver.text_dump();
    assert!(dump.has("TERM is set by zookeepr itself."), "{:?}", dump.strings());
    app.driver.keys("ctrl-a").type_text("GREETING=goodbye").keys("enter");
    assert!(!app.driver.layout().has_id("palette.query.input"));
    let text = file.text();
    assert!(
        text.starts_with("# mine\n[variables]\nGREETING = \"hello\"") && text.contains("[project_variables."),
        "{text}"
    );
    let has = |name: &str| {
        if cfg!(windows) {
            format!("$env:{name}")
        } else {
            format!("${name}")
        }
    };
    let (greeting, token) = (has("GREETING"), has("MY_TOKEN"));
    app.new_tab_and_run(&format!("echo \"[{greeting} {token}]\""), "[goodbye hunter2]");

    open(&mut app);
    assert!(shown(&mut app, "all terminals, overridden"));
    choose(&mut app, "var:project:GREETING");
    choose(&mut app, "varremove:project:GREETING");
    assert!(!file.text().contains("goodbye"));
    app.new_tab_and_run(&format!("echo \"[{greeting}]\""), "[hello]");
}
