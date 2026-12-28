//! Changed pictures among the changes: the old one beside the new one, asked for when in sight.

use std::path::Path;

use image::{Rgba, RgbaImage};
use zookeepr_app::vm::files::state::shown::Kind;

use super::live::{Repo, git};
use crate::harness::render::Shot;
use crate::narrow::resize_to;

/// A PNG of one colour at `path`.
fn png(path: &Path, (width, height): (u32, u32), color: [u8; 3]) {
    let [r, g, b] = color;
    RgbaImage::from_pixel(width, height, Rgba([r, g, b, 255]))
        .save(path)
        .expect("a png");
}

fn svg(path: &Path, width: u32) {
    let text = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"40\">\n\
         <rect width=\"{width}\" height=\"40\" fill=\"#c89aff\"/>\n</svg>\n"
    );
    std::fs::write(path, text).expect("an svg");
}

/// A repository in which `changed.png` grew, `gone.png` went, `new.png` came and `flow.svg` got wider.
fn repo() -> Repo {
    let repo = Repo::start(true);
    let at = |name: &str| repo.dir.join(name);
    png(&at("changed.png"), (40, 20), [255, 0, 0]);
    png(&at("gone.png"), (10, 10), [0, 255, 0]);
    svg(&at("flow.svg"), 80);
    git(&repo.home, &repo.dir, &["add", "."]);
    git(&repo.home, &repo.dir, &["commit", "-qm", "pictures"]);
    png(&at("changed.png"), (80, 40), [0, 0, 255]);
    std::fs::remove_file(at("gone.png")).expect("removed");
    png(&at("new.png"), (30, 30), [255, 255, 0]);
    svg(&at("flow.svg"), 120);
    repo.refresh();
    repo
}

/// The changes on the page, with every picture in sight drawn.
fn open(repo: &mut Repo) {
    repo.wait("git's answer", |a| a.driver.layout().has_id("files.side.changes"));
    repo.app.driver.click("files.side.changes");
    repo.wait("the list", |a| {
        a.driver.layout().has_id("changes.row:unstaged/changed.png")
    });
    repo.app.driver.click("changes.row:unstaged/changed.png");
}

fn size(shot: &Shot, side: &str, path: &str) -> (i32, i32) {
    let bounds = shot.bounds_of(&format!("page.compare.picture.{side}:unstaged/{path}"));
    (bounds.w.round() as i32, bounds.h.round() as i32)
}

fn drawn(repo: &mut Repo, ids: &[&str]) {
    repo.wait("the pictures", |a| {
        let shot = a.driver.layout();
        ids.iter().all(|id| shot.has_id(id))
    });
}

/// AC-FILES-55, 56: each side there is, in its size, and the SVG with its switch to the lines.
#[test]
fn a_changed_picture_is_shown_as_it_was_and_is() {
    let mut repo = repo();
    open(&mut repo);
    drawn(
        &mut repo,
        &[
            "page.compare.picture.old:unstaged/changed.png",
            "page.compare.picture.new:unstaged/changed.png",
            "page.compare.picture.old:unstaged/flow.svg",
            "page.compare.picture.new:unstaged/flow.svg",
        ],
    );
    let shot = repo.app.driver.layout();
    assert_eq!(size(&shot, "old", "changed.png"), (40, 20));
    assert_eq!(size(&shot, "new", "changed.png"), (80, 40));
    assert_eq!(size(&shot, "old", "flow.svg"), (80, 40));
    assert_eq!(size(&shot, "new", "flow.svg"), (120, 40));
    let halves = |shot: &Shot| {
        let old = shot.bounds_of("page.compare.old:unstaged/changed.png");
        (old, shot.bounds_of("page.compare.new:unstaged/changed.png"))
    };
    let (old, new) = halves(&shot);
    assert!(new.y >= old.y + old.h, "below each other where there is no room");
    resize_to(&mut repo.app.driver, (1600.0, 900.0));
    let (old, new) = halves(&repo.app.driver.layout());
    assert!(new.x >= old.x + old.w && (new.y - old.y).abs() < 1.0, "side by side");

    repo.app.driver.click("page.file:unstaged/flow.svg.look");
    let shot = repo.app.driver.layout();
    assert!(!shot.has_id("page.compare:unstaged/flow.svg") && shot.has_id("page.compare:unstaged/changed.png"));
    assert_eq!(repo.app.read(|r, _| r.ui_state().files.code.clone()), [Kind::Svg]);
    repo.app.driver.keys("v");
    drawn(&mut repo, &["page.compare.picture.new:unstaged/flow.svg"]);

    // Added and deleted: the one there is.
    repo.app.driver.click("changes.row:unstaged/new.png");
    drawn(&mut repo, &["page.compare.picture.new:unstaged/new.png"]);
    assert!(!repo.app.driver.layout().has_id("page.compare.old:unstaged/new.png"));
    repo.app.driver.click("changes.row:unstaged/gone.png");
    drawn(&mut repo, &["page.compare.picture.old:unstaged/gone.png"]);
    assert!(!repo.app.driver.layout().has_id("page.compare.new:unstaged/gone.png"));

    // What is written meanwhile is shown.
    png(&repo.dir.join("new.png"), (60, 20), [0, 255, 255]);
    // A line more, so that git's count changes and the app looks again.
    std::fs::write(repo.dir.join("a.txt"), "rewritten\n").expect("a file");
    repo.refresh();
    repo.app.driver.click("changes.row:unstaged/new.png");
    repo.wait("the new one", |a| {
        let shot = a.driver.layout();
        shot.has_id("page.compare.picture.new:unstaged/new.png") && size(&shot, "new", "new.png") == (60, 20)
    });
}

/// AC-FILES-55: many changed pictures are not all read at once.
#[test]
fn only_the_pictures_in_sight_are_asked_for() {
    let repo = Repo::start(true);
    for n in 0..40 {
        png(&repo.dir.join(format!("p{n:02}.png")), (200, 200), [n * 6, 0, 0]);
    }
    let mut repo = repo;
    repo.refresh();
    repo.wait("git's answer", |a| a.driver.layout().has_id("files.side.changes"));
    repo.app.driver.click("files.side.changes");
    repo.wait("the list", |a| a.driver.layout().has_id("changes.row:unstaged/p00.png"));
    let hub = repo.app.read(|r, _| r.files_hub().clone());
    repo.app.driver.cx.update(|cx| drop(hub.read(cx).take_asked()));
    repo.app.driver.click("changes.row:unstaged/p00.png");
    drawn(&mut repo, &["page.compare.picture.new:unstaged/p00.png"]);
    let asked = repo.app.driver.cx.update(|cx| hub.read(cx).take_asked());
    let pictures = asked.iter().filter(|method| **method == "changes.file").count();
    assert!((1..=8).contains(&pictures), "{pictures} of 40");
}
