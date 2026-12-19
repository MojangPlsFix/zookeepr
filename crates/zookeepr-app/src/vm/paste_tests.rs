//! Paste decisions: chord routing, image route per harness, text safety, path quoting per shell, WSL translation
//! and the clipboard image's PNG.

use super::*;

fn wsl_target() -> PasteTarget {
    PasteTarget::new("wsl:Ubuntu", "/bin/bash", true, Some("/mnt/"), None, true)
}

fn native(shell: &str) -> PasteTarget {
    PasteTarget::new("native", shell, true, None, None, true)
}

#[test]
fn a_chord_pastes_text_then_files_then_an_image() {
    let files = || vec![r"C:\a.png".to_owned()];
    assert_eq!(clip(["ab", "c"], files(), true), Clip::Text("abc".into()));
    assert_eq!(clip([], files(), true), Clip::Files(files()));
    assert_eq!(clip([""], Vec::new(), true), Clip::Image);
    assert_eq!(clip([], Vec::new(), false), Clip::Nothing);
}

#[test]
fn every_harness_gets_the_path_when_the_core_takes_files() {
    let all = [
        Some(Harness::Claude),
        Some(Harness::Codex),
        Some(Harness::Omp),
        Some(Harness::Pi),
        Some(Harness::Shell),
        None,
    ];
    for harness in all {
        assert_eq!(image_route(harness, true), ImageRoute::PastePath, "{harness:?}");
        // An older core: the program reads the clipboard on its own key, as before.
        assert_eq!(image_route(harness, false), ImageRoute::ForwardKey, "{harness:?}");
    }
}

#[test]
fn the_harness_comes_from_the_tab_then_its_status_app() {
    assert_eq!(harness_of(Some("codex"), Some("claude-code")), Some(Harness::Codex));
    assert_eq!(harness_of(None, Some("claude-code")), Some(Harness::Claude));
    assert_eq!(harness_of(None, Some("codex")), Some(Harness::Codex));
    assert_eq!(harness_of(None, Some("omp")), Some(Harness::Omp));
    assert_eq!(harness_of(None, Some("oh-my-pi")), Some(Harness::Omp));
    assert_eq!(harness_of(None, Some("pi")), Some(Harness::Pi));
    assert_eq!(harness_of(Some("shell"), Some("pi")), Some(Harness::Pi));
    assert_eq!(harness_of(Some("vim"), Some("aider")), None);
    assert_eq!(harness_of(None, None), None);
}

#[test]
fn the_target_follows_environment_and_shell() {
    let wsl = wsl_target();
    assert_eq!(wsl.shell, ShellKind::Posix);
    assert_eq!(
        wsl.wsl,
        Some(WslTarget {
            distro: "Ubuntu".into(),
            automount_root: "/mnt/".into()
        })
    );
    let defaulted = PasteTarget::new("wsl:Arch", "/bin/zsh", true, None, Some(Harness::Pi), false);
    assert_eq!(defaulted.wsl.map(|w| w.automount_root), Some("/mnt/".into()));
    assert_eq!((defaulted.harness, defaulted.takes_files), (Some(Harness::Pi), false));
    assert_eq!(native("powershell.exe").shell, ShellKind::PowerShell);
    assert_eq!(
        native(r"C:\Program Files\PowerShell\7\pwsh.exe").shell,
        ShellKind::PowerShell
    );
    assert_eq!(native(r"C:\Windows\System32\CMD.EXE").shell, ShellKind::Cmd);
    assert_eq!(native(r"C:\Program Files\Git\bin\bash.exe").shell, ShellKind::Posix);
    assert_eq!(native("zsh").shell, ShellKind::Posix);
    assert_eq!(native("sh").shell, ShellKind::Posix);
    assert_eq!(native("fish").shell, ShellKind::Posix);
    assert_eq!(native("nu.exe").shell, ShellKind::PowerShell);
    let linux = PasteTarget::new("native", "/bin/bash", false, None, None, true);
    assert_eq!((linux.shell, linux.wsl), (ShellKind::Posix, None));
    assert_eq!(
        PasteTarget::new("native", "cmd.exe", false, None, None, true).shell,
        ShellKind::Posix
    );
}

#[test]
fn text_is_neutralized_even_against_a_nested_end_marker() {
    // `ESC[20` `ESC[201~` `1~`: removing the marker once would rebuild it; ESC never survives at all.
    let nested = "a\x1b[20\x1b[201~1~b";
    let safe = sanitize_text(nested, true);
    assert_eq!(safe, "a\u{241B}[20\u{241B}[201~1~b");
    assert!(!safe.contains('\x1b'));
    assert_eq!(sanitize_text("x\x1b]52;c;aGk=\x07y", true), "x\u{241B}]52;c;aGk=y");
    assert_eq!(sanitize_text("a\u{9b}201~\u{7f}\0b\tc", true), "a201~b\tc");
    assert_eq!(sanitize_text("one\r\ntwo\nthree\r", true), "one\ntwo\nthree\r");
}

#[test]
fn unbracketed_text_is_trimmed_when_single_line_and_breaks_become_cr() {
    assert_eq!(sanitize_text("ls -la  \t", false), "ls -la");
    assert_eq!(sanitize_text("ls -la\r\n", false), "ls -la");
    assert_eq!(sanitize_text("ls -la\n\n ", false), "ls -la");
    assert_eq!(sanitize_text("   ", false), "");
    assert_eq!(sanitize_text("  a b", false), "  a b");
    assert_eq!(sanitize_text("one\r\ntwo\n", false), "one\rtwo\r");
    assert_eq!(sanitize_text("one\rtwo ", false), "one\rtwo ");
    // Bracketed text keeps its trailing whitespace and line feeds.
    assert_eq!(sanitize_text("ls -la \n", true), "ls -la \n");
}

#[test]
fn paths_are_quoted_per_shell() {
    let cases = [
        ("/home/u/a.png", ShellKind::Posix, "/home/u/a.png"),
        ("/home/u/a b.txt", ShellKind::Posix, "'/home/u/a b.txt'"),
        ("/tmp/it's", ShellKind::Posix, r"'/tmp/it'\''s'"),
        ("~/x", ShellKind::Posix, "'~/x'"),
        ("/a/~b=c,d@e%f+g:h", ShellKind::Posix, "/a/~b=c,d@e%f+g:h"),
        ("=cmd", ShellKind::Posix, "'=cmd'"),
        ("/tmp/$(rm -rf ~)", ShellKind::Posix, "'/tmp/$(rm -rf ~)'"),
        ("/tmp/東京.txt", ShellKind::Posix, "/tmp/東京.txt"),
        ("", ShellKind::Posix, "''"),
        ("/a-b_c.d", ShellKind::Posix, "/a-b_c.d"),
        ("C:/a-b_c.txt", ShellKind::PowerShell, "C:/a-b_c.txt"),
        (r"C:\Users\me\a.txt", ShellKind::PowerShell, r"C:\Users\me\a.txt"),
        (r"C:\Users\me\a b.txt", ShellKind::PowerShell, r"'C:\Users\me\a b.txt'"),
        (r"C:\it's\$x", ShellKind::PowerShell, r"'C:\it''s\$x'"),
        (r"C:\Users\me\a.txt", ShellKind::Cmd, r"C:\Users\me\a.txt"),
        (r"C:\a b&c.txt", ShellKind::Cmd, r#""C:\a b&c.txt""#),
    ];
    for (path, shell, quoted) in cases {
        assert_eq!(quote_path(path, shell), quoted, "{path:?} {shell:?}");
    }
}

#[test]
fn image_paths_are_raw_or_escaped_for_agents() {
    assert_eq!(
        image_path_text("/s/files/t_1/image.png", ShellKind::Posix),
        "/s/files/t_1/image.png"
    );
    assert_eq!(
        image_path_text("/home/a b/it's.png", ShellKind::Posix),
        r"/home/a\ b/it\'s.png"
    );
    assert_eq!(image_path_text("~/x.png", ShellKind::Posix), r"\~/x.png");
    assert_eq!(
        image_path_text(r"C:\s\image.png", ShellKind::PowerShell),
        r"C:\s\image.png"
    );
    assert_eq!(
        image_path_text(r"C:\Users\Jo Lo\image.png", ShellKind::Cmd),
        r#""C:\Users\Jo Lo\image.png""#
    );
    assert_eq!(
        image_path_text(r"C:\it's.png", ShellKind::PowerShell),
        r#""C:\it's.png""#
    );
}

#[test]
fn images_are_known_by_extension() {
    for path in ["a.png", "b.JPG", "c.jpeg", "/d.gif", "e.WebP"] {
        assert!(is_image(path), "{path}");
    }
    for path in ["a.txt", "png", "a.png.zip", "a.bmp", ""] {
        assert!(!is_image(path), "{path}");
    }
}

#[test]
fn windows_paths_are_translated_into_the_distro() {
    let t = wsl_target();
    assert_eq!(translate(r"\\wsl.localhost\Ubuntu\home\x", &t), Ok("/home/x".into()));
    assert_eq!(translate(r"\\wsl$\ubuntu\home\x", &t), Ok("/home/x".into()));
    assert_eq!(
        translate(r"C:\Users\me\a b.png", &t),
        Ok("/mnt/c/Users/me/a b.png".into())
    );
    assert_eq!(translate("/already/linux", &t), Ok("/already/linux".into()));
    assert_eq!(
        translate(r"\\wsl$\Other\x", &t),
        Err(Refusal::OtherDistro {
            distro: "Other".into(),
            target: "Ubuntu".into()
        })
    );
    assert_eq!(
        translate(r"\\server\share\x", &t),
        Err(Refusal::Unreachable {
            path: r"\\server\share\x".into(),
            target: "Ubuntu".into()
        })
    );
    let rooted = PasteTarget::new("wsl:Ubuntu", "/bin/sh", true, Some("/"), None, true);
    assert_eq!(translate(r"D:\x", &rooted), Ok("/d/x".into()));
    // The native environment keeps the path; a control character is refused everywhere.
    assert_eq!(translate(r"C:\x", &native("pwsh.exe")), Ok(r"C:\x".into()));
    assert_eq!(translate("/tmp/a\nb", &native("pwsh.exe")), Err(Refusal::Control));
    assert_eq!(translate("C:\\a\x1bb", &t), Err(Refusal::Control));
}

#[test]
fn dropped_files_paste_quoted_with_a_trailing_space() {
    let t = wsl_target();
    let paths = [r"C:\Users\me\a b.png".to_owned(), r"C:\Users\me\it's.txt".to_owned()];
    assert_eq!(
        paths_text(&paths, &t),
        Ok(r"/mnt/c/Users/me/a\ b.png '/mnt/c/Users/me/it'\''s.txt' ".into())
    );
    let ps = native("powershell.exe");
    let win = [r"C:\x\a b.txt".to_owned(), r"C:\x\b.png".to_owned()];
    assert_eq!(paths_text(&win, &ps), Ok(r"'C:\x\a b.txt' C:\x\b.png ".into()));
    // One refused path refuses the whole drop.
    let mixed = [r"C:\ok.txt".to_owned(), r"\\wsl$\Other\x".to_owned()];
    assert!(matches!(paths_text(&mixed, &t), Err(Refusal::OtherDistro { .. })));
    assert_eq!(paths_text(&[], &t), Ok(String::new()));
}

#[test]
fn the_put_path_pastes_in_image_form() {
    let t = wsl_target();
    assert_eq!(
        put_path_text("/home/u/.local/state/zookeepr/files/t_1/image.png", &t),
        Ok("/home/u/.local/state/zookeepr/files/t_1/image.png".into())
    );
    assert_eq!(put_path_text("/x y/image.png", &t), Ok(r"/x\ y/image.png".into()));
    assert_eq!(put_path_text("/x\n/image.png", &t), Err(Refusal::Control));
}

#[test]
fn refusals_read_as_notices() {
    assert_eq!(
        Refusal::Control.to_string(),
        "Can't paste a path that holds a control character."
    );
    let other = Refusal::OtherDistro {
        distro: "Debian".into(),
        target: "Ubuntu".into(),
    };
    assert_eq!(
        other.to_string(),
        "Can't paste a file from Debian into a terminal in Ubuntu."
    );
    let far = Refusal::Unreachable {
        path: r"\\nas\x".into(),
        target: "Ubuntu".into(),
    };
    assert_eq!(far.to_string(), r"Can't paste \\nas\x: Ubuntu can't reach it.");
    assert_eq!(
        ImageError::TooLarge.to_string(),
        "Can't paste the image: it is larger than 8 MiB."
    );
    assert_eq!(ImageError::Unsupported.to_string(), "Can't paste this kind of image.");
    assert_eq!(
        ImageError::Decode("bad".into()).to_string(),
        "Can't read the image on the clipboard: bad"
    );
}

/// A 2×1 24-bit BMP: one red and one blue pixel.
fn bmp() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&62u32.to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&2i32.to_le_bytes());
    b.extend_from_slice(&1i32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    b.extend_from_slice(&[0, 0, 255, 255, 0, 0, 0, 0]);
    b
}

#[test]
fn clipboard_bitmaps_become_png_under_the_cap() {
    let png = png_bytes(ImageFormat::Bmp, bmp(), 1 << 20).expect("png");
    let back = image::load_from_memory_with_format(&png, image::ImageFormat::Png).expect("decodes");
    let rgb = back.to_rgb8();
    assert_eq!((rgb.width(), rgb.height()), (2, 1));
    assert_eq!(
        (rgb.get_pixel(0, 0).0, rgb.get_pixel(1, 0).0),
        ([255, 0, 0], [0, 0, 255])
    );
    // A PNG passes as it is; the cap counts the PNG.
    assert_eq!(png_bytes(ImageFormat::Png, png.clone(), png.len()), Ok(png.clone()));
    assert_eq!(
        png_bytes(ImageFormat::Png, png.clone(), png.len() - 1),
        Err(ImageError::TooLarge)
    );
    assert_eq!(
        png_bytes(ImageFormat::Other, png, 1 << 20),
        Err(ImageError::Unsupported)
    );
    assert!(matches!(
        png_bytes(ImageFormat::Tiff, bmp(), 1 << 20),
        Err(ImageError::Decode(_))
    ));
    for format in [ImageFormat::Jpeg, ImageFormat::Gif, ImageFormat::Webp] {
        assert!(
            matches!(png_bytes(format, bmp(), 1 << 20), Err(ImageError::Decode(_))),
            "{format:?}"
        );
    }
}

#[test]
fn a_refused_multi_line_paste_asks_first() {
    let dialog = confirm_dialog("t_1", "make\rmake install\r".into());
    assert_eq!(dialog.title, "Paste 2 lines?");
    assert_eq!(dialog.confirm, "Paste");
    assert_eq!(
        dialog.action,
        Action::Paste {
            terminal: "t_1".into(),
            text: "make\rmake install\r".into()
        }
    );
    assert_eq!(dialog.subject(), crate::vm::close::Subject::Tab("t_1"));
    assert_eq!(confirm_dialog("t_1", "a\rb\r\rc".into()).title, "Paste 3 lines?");
    assert_eq!(confirm_dialog("t_1", "\r".into()).title, "Paste 2 lines?");
}
