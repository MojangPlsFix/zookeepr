//! Files of the changes that are folded (AC-FILES-88, 89) or ticked as seen (AC-FILES-90, 91), and files dragged out of the
//! sidebar (AC-FILES-92).

use zookeepr_app::vm::files::changes::Key;

use super::live::{Repo, git};
use crate::conn::App;

/// The files on the page of which only the header shows, and those ticked.
fn folded(app: &mut App) -> (Vec<String>, Vec<String>) {
    app.driver.layout();
    app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        let blocks = &files.changes.blocks;
        let paths = |of: &dyn Fn(&zookeepr_app::vm::files::block::Block) -> bool| {
            blocks.iter().filter(|b| of(b)).map(|b| b.path().to_owned()).collect()
        };
        let seen = |b: &zookeepr_app::vm::files::block::Block| b.id().is_some_and(|id| files.changes.is_seen(id));
        (paths(&|b| b.folded.is_some()), paths(&seen))
    })
}

fn names(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|path| (*path).to_owned()).collect()
}

/// AC-FILES-88 and 89: the header folds a file and opens it, and so does its key; a lock file folds by itself, says why and
/// is not asked for until it is opened, which a click on its row does.
#[test]
fn files_fold_by_hand_and_by_themselves() {
    let mut repo = Repo::start(true);
    std::fs::write(repo.dir.join("Cargo.lock"), "one\ntwo\n").expect("a lock file");
    repo.refresh();
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/a.txt");
    repo.wait("the diff", |a| a.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
    let lock = "page.file:unstaged/Cargo.lock";
    assert_eq!(folded(&mut repo.app).0, ["Cargo.lock"]);
    let doc = |repo: &mut Repo| {
        repo.app.read(|r, cx| {
            let blocks = &r.files_hub().read(cx).files().changes.blocks;
            let block = blocks.iter().find(|block| block.path() == "Cargo.lock");
            block.expect("it is listed").doc.is_some()
        })
    };
    assert!(!doc(&mut repo), "nobody asked for it");
    repo.app.driver.keys("home");
    assert!(repo.app.driver.layout().has_id(&format!("{lock}.folded")));
    assert!(repo.app.driver.text_dump().has("Generated"));

    repo.app.driver.click("changes.row:unstaged/Cargo.lock");
    repo.wait("its lines", |_| true);
    assert!(folded(&mut repo.app).0.is_empty() && doc(&mut repo));
    repo.app.driver.click(&format!("{lock}.fold"));
    assert_eq!(folded(&mut repo.app).0, ["Cargo.lock"]);
    repo.app.driver.keys("f");
    assert!(folded(&mut repo.app).0.is_empty());

    repo.app.driver.click("changes.row:unstaged/a.txt").keys("ctrl-shift-p");
    repo.app.driver.type_text("fold file").keys("enter");
    assert_eq!(folded(&mut repo.app).0, ["a.txt"]);
    assert!(!repo.app.driver.layout().has_id("page.gap:unstaged/a.txt:0"));
}

/// AC-FILES-90 and 91: a tick by the key goes on to the next file, by the box in the list it stays there; an edit takes it
/// away, staging does not, and it is there after a restart.
#[test]
fn a_ticked_file_stays_so_until_it_changes() {
    let mut repo = Repo::start(true);
    repo.changes();
    repo.app.driver.click("changes.row:unstaged/src/b.txt");
    repo.wait("the diff", |a| {
        a.driver.layout().has_id("page.gap:unstaged/src/b.txt:0")
    });
    assert!(!repo.app.driver.layout().has_id("changes.seen"), "nothing is ticked");
    repo.app.driver.keys("x");
    let both = |paths: &[&str]| (names(paths), names(paths));
    assert_eq!(folded(&mut repo.app), both(&["src/b.txt"]));
    let told = repo.app.driver.text_dump();
    assert!(told.has("1 / 2") && told.has("1 / 2 seen"));
    let top = repo.app.read(|r, cx| {
        let view = &r.files_hub().read(cx).files().changes;
        view.gone_to().map(|at| view.blocks[at].path().to_owned())
    });
    assert_eq!(top.as_deref(), Some("a.txt"), "the next one is before him");
    let marked = repo.app.read(|r, cx| {
        let files = r.files_hub().read(cx).files();
        files.list.cursor() == files.changes.blocks[1].id().cloned().map(Key::File).as_ref()
    });
    assert!(marked, "and marked in the list");
    repo.app.driver.click("changes.row:unstaged/a.txt.seen");
    assert_eq!(folded(&mut repo.app), both(&["src/b.txt", "a.txt"]));

    let path = repo.dir.join("a.txt");
    let text = std::fs::read_to_string(&path).expect("the file");
    std::fs::write(&path, text.replace("line five\n", "line FIVE\n")).expect("an edit");
    repo.refresh();
    repo.wait("the edit", |a| folded(a).1.len() == 1);
    assert_eq!(folded(&mut repo.app), both(&["src/b.txt"]));

    git(&repo.home, &repo.dir, &["add", "src/b.txt"]);
    repo.refresh();
    repo.wait("the staged file", |a| {
        a.driver.layout().has_id("changes.row:staged/src/b.txt")
    });
    assert_eq!(folded(&mut repo.app), both(&["src/b.txt"]));
    let kept = repo.app.read(|r, cx| {
        let place = r.files_hub().read(cx).place().expect("a worktree").clone();
        r.ui_state().files.kept_in(&place.env, &place.worktree).ticks
    });
    assert!(kept.paths().any(|path| path == "src/b.txt"));
}

/// AC-FILES-92: a file and a folder that are dragged from the list into the terminal are typed there as whole paths, quoted,
/// without Enter, and the terminal gets the keyboard. Let go elsewhere, nothing happens.
#[test]
fn a_file_is_dragged_into_the_terminal() {
    let mut repo = Repo::start(true);
    let name = "it's $HOME.txt";
    std::fs::write(repo.dir.join(name), "x\n").expect("a file");
    repo.refresh();
    repo.app.new_tab_and_run("echo ready$((1+1))", "ready2");
    repo.app.driver.type_text("cat ");
    repo.app.driver.keys("ctrl-shift-g ctrl-shift-g");
    let row = format!("files.tree.row:{name}");
    repo.wait("the file", |a| a.driver.layout().has_id(&row));
    let drag = |repo: &mut Repo, id: &str, to: (f32, f32)| {
        let (x, y) = repo.app.driver.hold(id);
        repo.app.driver.drag_to((x - 8.0, y));
        repo.app.driver.drag_to(to);
        repo.app.driver.layout();
        repo.app.driver.release(to);
    };
    let at = repo.app.driver.cell_at(10, 8);
    let terminal = (f32::from(at.x), f32::from(at.y));
    let before = repo.app.screen();
    drag(&mut repo, &row, (terminal.0, 4.0));
    assert_eq!(repo.app.screen(), before, "over the strip");
    assert!(!repo.app.read(|r, _| r.files_page_shown()), "a drag is no click");
    drag(&mut repo, &row, terminal);
    // As the shell in front reads it: PowerShell doubles the quote.
    let quoted = if cfg!(windows) {
        format!(r"'{}\it''s $HOME.txt'", repo.dir.display())
    } else {
        format!(r"'{}/it'\''s $HOME.txt'", repo.dir.display())
    };
    let flat = |app: &mut App| app.screen().unwrap_or_default().replace('\n', "");
    repo.app
        .wait("the path", |a| flat(a).contains(&format!("cat {quoted}")));
    repo.app.driver.keys("enter");
    repo.app.wait("what the file says", |a| {
        a.screen().is_some_and(|s| s.lines().any(|line| line.trim() == "x"))
    });

    drag(&mut repo, "files.tree.row:src", terminal);
    let folder = repo.dir.join("src").display().to_string();
    repo.app.wait("the folder", |a| flat(a).contains(&folder));
}
