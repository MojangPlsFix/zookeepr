//! GIFs that move: while they are painted, until a click, and not with less motion.

use std::time::Duration;

use image::codecs::gif::GifEncoder;
use image::{Delay, Frame, Rgba, RgbaImage};
use zookeepr_app::ui::animation::Turned;

use super::live::Repo;

/// Three frames of 40 × 30 px, 100 ms each.
fn gif() -> Vec<u8> {
    let mut file = Vec::new();
    {
        let mut gif = GifEncoder::new(&mut file);
        for shade in [60, 140, 220] {
            let pixels = RgbaImage::from_pixel(40, 30, Rgba([shade, 0, 0, 255]));
            let frame = Frame::from_parts(pixels, 0, 0, Delay::from_numer_denom_ms(100, 1));
            gif.encode_frame(frame).expect("a frame");
        }
    }
    file
}

/// A folder with `demo.gif` on the page and `a.txt` beside it.
fn playing() -> Repo {
    let mut repo = Repo::start(false);
    std::fs::write(repo.dir.join("demo.gif"), gif()).expect("a gif");
    // A folder without git is looked at anew by its button.
    repo.app.driver.keys("ctrl-shift-g ctrl-shift-g");
    repo.wait("the files", |a| a.driver.layout().has_id("files.tree.row:demo.gif"));
    repo.app.driver.click("files.tree.row:demo.gif");
    repo.wait("the picture", |a| a.driver.layout().has_id("page.picture"));
    repo
}

/// The frames that came up while a second went by.
fn turned(repo: &mut Repo) -> u64 {
    let count = |repo: &mut Repo| {
        repo.app
            .driver
            .cx
            .update(|cx| cx.try_global::<Turned>().map_or(0, |turned| turned.0))
    };
    // What a click or a setting changed is seen at the next frame.
    repo.app.driver.layout();
    let before = count(repo);
    for _ in 0..10 {
        repo.app.driver.advance(Duration::from_millis(100));
        repo.app.driver.layout();
    }
    count(repo) - before
}

/// AC-FILES-65, 66: it plays on the page, a click stops and starts it, with less motion it stands, and one that is not
/// painted any more is not played.
#[test]
fn a_gif_plays_while_it_is_seen_and_a_click_stops_it() {
    let mut repo = playing();
    assert!(turned(&mut repo) >= 8);

    repo.app.driver.click("page.picture");
    assert_eq!(turned(&mut repo), 0, "stopped");
    repo.app.driver.click("page.picture");
    assert!(turned(&mut repo) >= 8, "started");

    repo.app.driver.click("files.tree.row:a.txt");
    repo.wait("the other file", |a| a.driver.layout().has_id("page.code"));
    assert_eq!(turned(&mut repo), 0, "not on the page");
}

#[test]
fn with_less_motion_a_gif_stands_until_it_is_clicked() {
    let mut repo = playing();
    repo.app.driver.cx.update(|cx| cx.set_reduce_motion(true));
    turned(&mut repo);
    assert_eq!(turned(&mut repo), 0);
    repo.app.driver.click("page.picture");
    assert!(turned(&mut repo) >= 8);
}

#[test]
fn a_gif_in_a_markdown_file_plays_and_a_click_stops_it() {
    let mut repo = Repo::start(false);
    std::fs::write(repo.dir.join("demo.gif"), gif()).expect("a gif");
    std::fs::write(repo.dir.join("README.md"), "# Demo\n\n![demo](demo.gif)\n").expect("a text");
    repo.app.driver.keys("ctrl-shift-g ctrl-shift-g");
    repo.wait("the files", |a| a.driver.layout().has_id("files.tree.row:README.md"));
    repo.app.driver.click("files.tree.row:README.md");
    repo.wait("the picture", |a| a.driver.layout().has_id("page.text.picture:demo"));
    assert!(turned(&mut repo) >= 8);
    repo.app.driver.click("page.text.picture:demo");
    assert_eq!(turned(&mut repo), 0, "stopped");
}
