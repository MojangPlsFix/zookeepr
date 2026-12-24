//! Pictures and files for a terminal on a server (docs/acceptance/servers.md, G), through the whole root: a real core as
//! the server `ssh:build`, whose files are its own home's. What may go and how large the parts are is decided in
//! `vm/paste/send.rs`.

use std::path::PathBuf;

use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths, Image, ImageFormat};
use zookeepr_app::conn::Item;
use zookeepr_app::vm::remove::NoticeKind;
use zookeepr_app::vm::tree::RowKey;

use crate::conn::{App, Home};

/// The server with a tab that waits for input, and a folder of this computer.
fn open() -> (App, Home, PathBuf) {
    let mut server = Home::new();
    let mut app = App::open_envs(vec![server.spec_as("ssh:build", "Build box")], None);
    app.connected(&mut server);
    app.new_tab_and_run("echo ready", "ready");
    let here = server.root.join("this pc");
    std::fs::create_dir_all(&here).expect("folder");
    (app, server, here)
}

fn paste(app: &mut App, entry: ClipboardEntry) {
    let item = ClipboardItem { entries: vec![entry] };
    app.driver.cx.update(|cx| cx.write_to_clipboard(item));
    app.driver.keys("ctrl-v");
}

fn paste_files(app: &mut App, paths: &[PathBuf]) {
    paste(
        app,
        ClipboardEntry::ExternalPaths(ExternalPaths(paths.iter().cloned().collect())),
    );
}

fn error(app: &mut App) -> Option<String> {
    app.read(|r, _| {
        r.notice()
            .filter(|n| n.kind == NoticeKind::Error)
            .map(|n| n.text.clone())
    })
}

/// Files with those names and contents, on the server's disk under `<state>/files`: the terminal's or the staged ones.
fn arrived(server: &Home, staged: bool) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    for dir in std::fs::read_dir(server.state().join("files"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if (dir.file_name() == ".staging") == staged {
            for file in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                found.push((name, std::fs::read(file.path()).unwrap_or_default()));
            }
        }
    }
    found.sort();
    found
}

/// Whether the screen shows `text`, wherever its rows break.
fn on_screen(app: &mut App, text: &str) -> bool {
    app.screen().is_some_and(|s| s.replace(['\n', '\r'], "").contains(text))
}

/// AC-SSH-58: pasted files of this computer arrive on the server byte for byte, one in many parts, and their paths there
/// are typed; so does the clipboard's picture.
#[test]
fn pasted_files_and_pictures_arrive_and_their_paths_are_typed() {
    let (mut app, server, here) = open();
    let long: Vec<u8> = (0..300_000u32).map(|i| (i / 7) as u8).collect();
    let files = [here.join("a b (März).txt"), here.join("long.bin")];
    std::fs::write(&files[0], "text").expect("file");
    std::fs::write(&files[1], &long).expect("file");
    app.driver.type_text("echo ");
    paste_files(&mut app, &files);
    app.wait("both paths", |a| {
        on_screen(a, "a_b__M_rz_.txt") && on_screen(a, "long.bin")
    });
    assert_eq!(
        arrived(&server, false),
        [
            ("a_b__M_rz_.txt".to_owned(), b"text".to_vec()),
            ("long.bin".to_owned(), long)
        ]
    );
    assert!(arrived(&server, true).is_empty());
    assert!(!on_screen(&mut app, "this pc"), "no path of this computer");

    let png = b"\x89PNG\r\n\x1a\nxyz".to_vec();
    paste(
        &mut app,
        ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, png.clone())),
    );
    app.wait("the picture's path", |a| on_screen(a, "image.png"));
    assert!(arrived(&server, false).contains(&("image.png".to_owned(), png)));
    assert_eq!(app.read(|r, _| r.notice().cloned()), None);
}

/// AC-SSH-58: a folder among the files, and a file that is too large, send nothing at all and say why.
#[test]
fn a_folder_or_a_large_file_sends_nothing_and_says_why() {
    let (mut app, server, here) = open();
    let (small, large, folder) = (here.join("small"), here.join("large.iso"), here.join("photos"));
    std::fs::write(&small, "x").expect("file");
    std::fs::create_dir(&folder).expect("folder");
    let sparse = std::fs::File::create(&large).expect("file");
    sparse.set_len((8 << 20) + 1).expect("sparse");
    for (paths, want) in [
        (
            vec![small.clone(), folder.clone()],
            "Could not send 2 files to Build box: photos is a folder, and only files can be sent",
        ),
        (
            vec![large],
            "Could not send large.iso to Build box: large.iso is larger than 8 MiB",
        ),
    ] {
        paste_files(&mut app, &paths);
        app.wait(want, |a| error(a).as_deref() == Some(want));
    }
    assert!(arrived(&server, false).is_empty() && arrived(&server, true).is_empty());
    assert!(!on_screen(&mut app, "small"));
}

/// AC-SSH-58: when the connection ends in the middle nothing is pasted, the server keeps nothing of it, and after the
/// reconnect files go again.
#[test]
fn a_cut_in_the_middle_leaves_nothing_and_the_next_paste_works() {
    let (mut app, server, here) = open();
    let long = here.join("long.bin");
    std::fs::write(&long, vec![7; 8 << 20]).expect("file");
    paste_files(&mut app, std::slice::from_ref(&long));
    app.wait("the first part", |_| !arrived(&server, true).is_empty());
    app.read(|r, _| r.deliver(0, Item::Ended("cut".into())));
    let want = "Could not send long.bin to Build box: the connection ended";
    app.wait(want, |a| error(a).as_deref() == Some(want));
    app.wait("nothing left there", |_| arrived(&server, true).is_empty());
    assert!(arrived(&server, false).is_empty());

    let small = here.join("small.txt");
    std::fs::write(&small, "x").expect("file");
    app.wait("the server again", |a| {
        a.phase() == Some(zookeepr_app::vm::conn_state::Phase::Connected)
            && a.read(|r, _| r.listed() && r.active_tab().and_then(|t| r.stream_of(t)).is_some())
    });
    paste_files(&mut app, &[small]);
    app.wait("the path", |a| on_screen(a, "small.txt"));
    assert!(!on_screen(&mut app, "long.bin"));
}

/// AC-SSH-60: nothing that needs a path of the server on this computer, or the other way round, is offered.
#[test]
fn a_server_offers_no_file_manager_and_no_image_icon() {
    let (mut app, server, _here) = open();
    assert!(!app.read(|r, cx| r.handles("worktree.reveal", cx)));
    assert!(app.read(|r, cx| r.handles("worktree.rename", cx)));
    let project = app.read(|r, cx| {
        r.projects().read(cx).tree().projects()[0]
            .project
            .id
            .as_str()
            .to_owned()
    });
    let (root, window) = (app.root.clone(), app.driver.window);
    let opened = app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| {
            r.open_edit("project.rename", &RowKey::Project(project), window, cx)
        })
    });
    assert!(opened.expect("window"));
    app.driver.click("modal.icon.custom");
    app.driver.type_text("rust");
    let shot = app.driver.capture();
    assert!(shot.has_id("modal.glyph_search") && !shot.has_id("modal.glyph.image"));
    drop(app);

    let mut app = App::open(&server);
    app.wait("the core as this computer's own", |a| {
        a.read(|r, cx| r.handles("worktree.reveal", cx))
    });
}
