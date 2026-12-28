//! What agents do with the sidebar and the page while the app has no window.

use serde_json::json;

use super::live::Repo;

/// An agent shows a file while the app is in the tray: the user finds it there when he is back, and its content too.
#[test]
fn a_file_shown_in_the_tray_is_there_with_its_content() {
    let mut repo = Repo::start(true);
    let dir = repo.dir.to_str().expect("UTF-8").to_owned();
    let made = repo.home.cli(&["terminal", "new", "--cwd", &dir], &[]);
    let terminal = made["id"].as_str().expect("an id").to_owned();
    repo.app.wait("the tab", |a| a.read(|r, _| r.active_tab().is_some()));

    let (root, window) = (repo.app.root.clone(), repo.app.driver.window);
    let cx = &mut repo.app.driver.cx;
    cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
    let said = repo.run(&terminal, &["files", "open", "src/b.txt"]);
    assert_eq!(said["ok"], json!(true), "{said}");
    let cx = &mut repo.app.driver.cx;
    cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.attach_window(window, cx))
    })
    .expect("the window");

    repo.app.wait("its tab", |a| a.driver.layout().has_id("tabs.page"));
    repo.app.driver.click("tabs.page");
    repo.wait("the file", |a| a.driver.layout().has_id("page.code"));
}
