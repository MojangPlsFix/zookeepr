//! A PDF on the page: its pages, what is drawn of them, and what one does that cannot be shown.

use zookeepr_app::vm::files::state::shown::Look;

use super::live::Repo;
use crate::conn::App;

const REPORT: &[u8] = include_bytes!("../fixtures/files/handbook/main/docs/report.pdf");
const LOCKED: &[u8] = include_bytes!("../../fixtures/pdf/locked.pdf");

/// A PDF of `pages` pages of 600 by 800 points, each with a line on it.
pub(crate) fn long(pages: usize) -> Vec<u8> {
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_owned()];
    let kids: String = (0..pages).map(|page| format!("{} 0 R ", 3 + 2 * page)).collect();
    objects.push(format!(
        "<< /Type /Pages /Kids [{kids}] /Count {pages} /MediaBox [0 0 600 800] >>"
    ));
    for page in 0..pages {
        let content = format!("0.2 w 72 {} m 500 700 l S", 100 + page % 500);
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /Contents {} 0 R >>",
            4 + 2 * page
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()));
    }
    let mut file = String::from("%PDF-1.7\n");
    let mut places = String::new();
    for (at, object) in objects.iter().enumerate() {
        places += &format!("{:010} 00000 n \n", file.len());
        file += &format!("{} 0 obj\n{object}\nendobj\n", at + 1);
    }
    let (start, size) = (file.len(), objects.len() + 1);
    file += &format!("xref\n0 {size}\n0000000000 65535 f \n{places}trailer\n<< /Size {size} /Root 1 0 R >>\n");
    file += &format!("startxref\n{start}\n%%EOF\n");
    file.into_bytes()
}

fn with(files: &[(&str, &[u8])]) -> Repo {
    let mut repo = Repo::start(false);
    write(&repo, files);
    repo.app.driver.keys("ctrl-shift-g ctrl-shift-g");
    let first = format!("files.tree.row:{}", files[0].0);
    repo.wait("the files", |a| a.driver.layout().has_id(&first));
    repo
}

fn write(repo: &Repo, files: &[(&str, &[u8])]) {
    for (name, bytes) in files {
        std::fs::write(repo.dir.join(name), bytes).expect("a file");
    }
}

fn open(repo: &mut Repo, name: &str) {
    repo.app.driver.click(&format!("files.tree.row:{name}"));
    repo.wait(name, |_| true);
}

fn hub<R>(app: &mut App, of: impl FnOnce(&zookeepr_app::ui::files::hub::Hub) -> R) -> R {
    app.read(|r, cx| of(r.files_hub().read(cx)))
}

/// The page he reads, and how many there are.
fn place(app: &mut App) -> (usize, usize) {
    app.driver.layout();
    hub(app, |hub| {
        hub.files()
            .pages()
            .map_or((0, 0), |pages| (pages.current(), pages.count()))
    })
}

/// AC-FILES-70: a PDF is its pages, with their number in the bar, the wheel and the keys go through them, and it has no code.
#[test]
fn a_pdf_is_read_page_by_page() {
    let mut repo = with(&[("report.pdf", REPORT)]);
    open(&mut repo, "report.pdf");
    let shot = repo.app.driver.layout();
    assert!(shot.has_id("page.sheet:1") && shot.has_id("page.number"));
    assert!(!shot.has_id("page.look") && !shot.has_id("page.code"));
    assert_eq!(place(&mut repo.app), (1, 3));
    let (page, sheet) = (shot.bounds_of("page.sheets"), shot.bounds_of("page.sheet:1"));
    assert_eq!((sheet.x - page.x, sheet.y - page.y), (24.0, 24.0));
    assert!(
        (sheet.w - (page.w - 48.0)).abs() < 1.0,
        "as wide as the page allows: {sheet:?} in {page:?}"
    );
    repo.app.driver.wheel("page.sheets", -200.0);
    assert_eq!(repo.app.driver.layout().bounds_of("page.sheet:1").y, sheet.y - 200.0);
    repo.app.driver.keys("end");
    assert_eq!(place(&mut repo.app), (3, 3));
    repo.app.driver.keys("home pagedown");
    assert_eq!(place(&mut repo.app).0, 2);
    repo.app.driver.keys("v c ctrl-a ctrl-c");
    let look = hub(&mut repo.app, |hub| {
        (hub.files().look(), hub.files().comments.open().is_some())
    });
    assert_eq!(
        look,
        (Look::Pages, false),
        "there is no code to turn to or to comment on"
    );
}

/// AC-FILES-71: the keys that zoom the terminal zoom the pages, about the pointer with the wheel; the terminal's text stays.
#[test]
fn the_pages_are_zoomed() {
    let mut repo = with(&[("report.pdf", REPORT)]);
    open(&mut repo, "report.pdf");
    let width = |repo: &mut Repo| repo.app.driver.layout().bounds_of("page.sheet:1").w;
    let whole = width(&mut repo);
    let zoom = |repo: &mut Repo| {
        let text = repo.app.read(|r, _| r.zoom().terminal.percent());
        (
            hub(&mut repo.app, |hub| hub.files().pages().map(|pages| pages.zoom())),
            text,
        )
    };
    repo.app.driver.keys("ctrl-= ctrl-= ctrl-=");
    assert_eq!(zoom(&mut repo), (Some(150), 100));
    assert!((width(&mut repo) - whole * 1.5).abs() < 1.5);
    // It is drawn as sharp once he stops.
    let drawn = |repo: &mut Repo| hub(&mut repo.app, |hub| hub.sheet_width(0));
    let blurred = drawn(&mut repo);
    repo.app.driver.advance(std::time::Duration::from_millis(200));
    repo.wait("the larger page", |_| true);
    assert_eq!(drawn(&mut repo), Some((width(&mut repo)).round() as u32));
    assert_ne!(drawn(&mut repo), blurred);
    repo.app.driver.keys("ctrl--");
    assert_eq!(zoom(&mut repo), (Some(125), 100));
    repo.app.driver.keys("ctrl-0");
    assert_eq!((zoom(&mut repo), width(&mut repo)), ((Some(100), 100), whole));
    // Without a PDF they are the terminal's again.
    repo.app.driver.click("files.tree.row:a.txt");
    repo.wait("a.txt", |a| a.driver.layout().has_id("page.code"));
    repo.app.driver.keys("ctrl-=");
    assert_eq!(zoom(&mut repo), (None, 110));
}

/// AC-FILES-72: only the pages in sight and the next one have pixels, and the process is there while the file is looked at.
#[test]
fn only_what_is_in_sight_is_drawn() {
    let mut repo = with(&[("long.pdf", &long(500))]);
    open(&mut repo, "long.pdf");
    assert_eq!(place(&mut repo.app), (1, 500));
    let sheets = |repo: &mut Repo| hub(&mut repo.app, |hub| hub.sheets());
    let seen = |repo: &mut Repo| {
        let shot = repo.app.driver.layout();
        let ids = shot.ids_matching("page.sheet:");
        ids.iter()
            .map(|b| b.id["page.sheet:".len()..].parse::<usize>().expect("a page"))
            .collect::<Vec<_>>()
    };
    for keys in ["home", "pagedown pagedown pagedown", "end", "pageup"] {
        repo.app.driver.keys(keys);
        let mut want: Vec<usize> = seen(&mut repo).iter().map(|page| page - 1).collect();
        want.extend(want.last().map(|last| last + 1).filter(|next| *next < 500));
        repo.wait("the pages", |a| hub(a, |hub| hub.sheets()).len() == want.len());
        assert_eq!(sheets(&mut repo), want, "{keys}");
    }
    // Nothing is drawn while nothing changes.
    repo.app.driver.app_draws();
    repo.app.driver.advance(std::time::Duration::from_secs(2));
    assert_eq!(repo.app.driver.app_draws(), 0);
    // The terminal in front of it, then the page again, where he was.
    let before = place(&mut repo.app);
    repo.app.driver.keys("escape");
    assert_eq!(
        (sheets(&mut repo), hub(&mut repo.app, |hub| hub.reads_paper())),
        (vec![], false)
    );
    repo.app.driver.click("tabs.page");
    repo.wait("the page again", |a| !hub(a, |hub| hub.sheets()).is_empty());
    assert_eq!(place(&mut repo.app), before);
}

/// AC-FILES-73: the place stays when the file is written anew, as far as the page is still there.
#[test]
fn he_stays_on_his_page_when_the_file_is_built_again() {
    let mut repo = Repo::start(true);
    write(&repo, &[("long.pdf", &long(9))]);
    repo.refresh();
    repo.wait("the file", |a| a.driver.layout().has_id("files.tree.row:long.pdf"));
    open(&mut repo, "long.pdf");
    repo.app.driver.keys("pagedown pagedown pagedown pagedown pagedown");
    let (page, _) = place(&mut repo.app);
    assert!((3..8).contains(&page), "{page}");
    let top = |repo: &mut Repo| {
        let shot = repo.app.driver.layout();
        shot.ids_matching("page.sheet:")
            .first()
            .map(|b| (b.id.clone(), b.bounds.y))
    };
    let before = top(&mut repo);
    write(&repo, &[("long.pdf", &long(30))]);
    repo.refresh();
    repo.wait("the new one", |a| place(a).1 == 30);
    assert_eq!((place(&mut repo.app).0, top(&mut repo)), (page, before));
    write(&repo, &[("long.pdf", &long(2))]);
    repo.refresh();
    repo.wait("a shorter one", |a| place(a).1 == 2);
    assert_eq!(place(&mut repo.app).0, 2);
}

/// AC-FILES-73: read while it was half written it is broken, and shown as soon as it is whole.
#[test]
fn a_pdf_that_is_whole_again_is_shown() {
    let mut repo = with(&[("report.pdf", &REPORT[..200])]);
    open(&mut repo, "report.pdf");
    assert!(hub(&mut repo.app, |hub| hub.files().paper_failed()));
    write(&repo, &[("report.pdf", REPORT)]);
    open(&mut repo, "report.pdf");
    repo.wait("its pages", |a| place(a) == (1, 3));
    assert!(repo.app.driver.layout().has_id("page.sheet:1"));
}

/// AC-FILES-74: one that cannot be shown says why in one line, with the way to its own program, and the next one is shown.
#[test]
fn a_pdf_that_cannot_be_shown_says_why() {
    let cut = &REPORT[..REPORT.len() / 3];
    let mut repo = with(&[
        ("cut.pdf", &cut[..200]),
        ("empty.pdf", b""),
        ("locked.pdf", LOCKED),
        ("report.pdf", REPORT),
        ("text.pdf", b"no PDF at all"),
    ]);
    for (name, why) in [
        ("cut.pdf", "it is broken or no PDF"),
        ("locked.pdf", "it has a password"),
        ("text.pdf", "it is broken or no PDF"),
        ("empty.pdf", "Empty file"),
    ] {
        open(&mut repo, name);
        let line = hub(&mut repo.app, |hub| hub.files().file.blocks[0].notes.concat());
        assert!(line.contains(why), "{name}: {line}");
        let shot = repo.app.driver.layout();
        assert!(shot.has_id("page.open") && !shot.has_id("page.number"), "{name}");
        assert!(!hub(&mut repo.app, |hub| hub.reads_paper()), "{name}");
    }
    open(&mut repo, "report.pdf");
    assert_eq!(place(&mut repo.app), (1, 3));
    assert!(!repo.app.driver.layout().has_id("page.open"));
}
