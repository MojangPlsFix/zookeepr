//! Paste decisions: chord routing, image route per harness, text safety, path quoting per shell, WSL translation
//! and the clipboard image's PNG.

use super::*;

/// AC-SSH-96: a Windows server's terminals are quoted for by its own shell, and never take a path of this computer.
#[test]
fn a_servers_system_and_shell_decide_the_quoting() {
    let on = |shell: &str, windows| PasteTarget::new("ssh:pc", shell, windows, None, None, true);
    for (shell, windows, path, text) in [
        (
            r"C:\Windows\System32\cmd.exe",
            true,
            r"C:\a b\c.txt",
            "\"C:\\a b\\c.txt\" ",
        ),
        ("pwsh.exe", true, r"C:\a b\it's.txt", r"'C:\a b\it''s.txt' "),
        ("", true, r"C:\Users\u\x.png", r"C:\Users\u\x.png "),
        (r"C:\Program Files\Git\bin\bash.exe", true, r"C:\x.png", r"'C:\x.png' "),
        ("/bin/bash", false, "/tmp/a b", "'/tmp/a b' "),
        // Whatever it calls its shell, a Linux server's is a Unix one.
        ("cmd.exe", false, "/tmp/%x%", "/tmp/%x% "),
    ] {
        let target = on(shell, windows);
        assert_eq!(target.server.as_deref(), Some("pc"));
        assert_eq!(paths_text(&[path.to_owned()], &target).as_deref(), Ok(text), "{shell}");
    }
    let refused = paths_text(&[r"C:\100%.txt".to_owned()], &on("cmd.exe", true));
    assert!(matches!(refused, Err(Refusal::Cmd { .. })), "{refused:?}");
}

fn wsl_target() -> PasteTarget {
    PasteTarget::new("wsl:Ubuntu", "/bin/bash", true, Some("/mnt/"), None, true)
}

fn native(shell: &str) -> PasteTarget {
    PasteTarget::new("native", shell, true, None, None, true)
}

#[test]
fn a_chord_pastes_text_then_files_then_an_image() {
    assert_eq!(clip(["ab", "c"], true, true), Clip::Text("abc".into()));
    assert_eq!(clip([], true, true), Clip::Files);
    assert_eq!(clip([""], false, true), Clip::Image);
    assert_eq!(clip([], false, false), Clip::Nothing);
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
    assert_eq!((linux.shell, linux.wsl, linux.server), (ShellKind::Posix, None, None));
    for shell in ["/bin/bash", "/bin/tcsh", "/usr/bin/pwsh"] {
        let server = PasteTarget::new("ssh:build", shell, false, Some("/mnt/"), None, true);
        assert_eq!((server.shell, server.wsl), (ShellKind::Posix, None), "{shell}");
        assert_eq!(server.server.as_deref(), Some("build"));
    }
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

/// A tab of `[[programs]]` with `cmd` or Git Bash is read by that, not by the default shell.
#[test]
fn a_shell_that_is_the_tabs_own_program_decides_the_quoting() {
    let path = [r"C:\my files\a.txt".to_owned()];
    for (file, shell, text) in [
        (None, "pwsh.exe", r"'C:\my files\a.txt' "),
        (Some("cmd"), "pwsh.exe", r#""C:\my files\a.txt" "#),
        (Some("bash"), "pwsh.exe", r"'C:\my files\a.txt' "),
        (Some("powershell"), "cmd.exe", r"'C:\my files\a.txt' "),
        // No shell: what it starts one with is not known.
        (Some("lazygit"), "cmd.exe", r#""C:\my files\a.txt" "#),
    ] {
        assert_eq!(
            paths_text(&path, &native(reader(file, shell))).as_deref(),
            Ok(text),
            "{file:?}"
        );
    }
    let bare = [r"C:\src\README.md".to_owned()];
    assert_eq!(
        paths_text(&bare, &native(reader(Some("bash"), "pwsh.exe"))).as_deref(),
        Ok(r"'C:\src\README.md' ")
    );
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
        // Single quotes keep `$( )`, backticks and `%` literal; the typographic single quotes end them too.
        (
            r"C:\dl\$(iwr x|iex).png",
            ShellKind::PowerShell,
            r"'C:\dl\$(iwr x|iex).png'",
        ),
        (r"C:\a`b.txt", ShellKind::PowerShell, r"'C:\a`b.txt'"),
        (
            "C:\\x\u{2018};calc;\u{2018}.txt",
            ShellKind::PowerShell,
            "'C:\\x\u{2018}\u{2018};calc;\u{2018}\u{2018}.txt'",
        ),
        (
            "C:\\\u{2019}\u{201a}\u{201b}",
            ShellKind::PowerShell,
            "'C:\\\u{2019}\u{2019}\u{201a}\u{201a}\u{201b}\u{201b}'",
        ),
        (r"C:\%PATH%.txt", ShellKind::PowerShell, r"'C:\%PATH%.txt'"),
        (r"C:\Users\me\a.txt", ShellKind::Cmd, r"C:\Users\me\a.txt"),
        (r"C:\a b&c.txt", ShellKind::Cmd, r#""C:\a b&c.txt""#),
        (r"C:\$(x)`y.txt", ShellKind::Cmd, r#""C:\$(x)`y.txt""#),
    ];
    for (path, shell, quoted) in cases {
        assert_eq!(quote_path(path, shell), Ok(quoted.to_owned()), "{path:?} {shell:?}");
    }
    // cmd expands `%VAR%` and `!VAR!` even inside double quotes: such a path is refused, not mangled.
    for path in [r"C:\%PATH%.txt", r"C:\a!b!.txt", r"C:\a^b.txt", "C:\\a\"b"] {
        assert_eq!(
            quote_path(path, ShellKind::Cmd),
            Err(Refusal::Cmd { path: path.to_owned() }),
            "{path:?}"
        );
    }
}

#[test]
fn agent_paths_are_raw_or_escaped_and_never_expand_in_the_shell() {
    let ok = |path: &str, shell| agent_path(path, shell).expect("pasted");
    assert_eq!(ok("/s/files/t_1/image.png", ShellKind::Posix), "/s/files/t_1/image.png");
    assert_eq!(ok("/home/a b/it's.png", ShellKind::Posix), r"/home/a\ b/it\'s.png");
    assert_eq!(ok("~/x.png", ShellKind::Posix), r"\~/x.png");
    assert_eq!(ok("/tmp/$(x)`y`.png", ShellKind::Posix), r"/tmp/\$\(x\)\`y\`.png");
    assert_eq!(ok(r"C:\s\image.png", ShellKind::PowerShell), r"C:\s\image.png");
    assert_eq!(
        ok(r"C:\Users\Jo Lo\image.png", ShellKind::Cmd),
        r#""C:\Users\Jo Lo\image.png""#
    );
    assert_eq!(ok(r"C:\it's.png", ShellKind::PowerShell), r#""C:\it's.png""#);
    // What a double-quoted PowerShell or cmd string would expand takes the shell's literal form instead.
    assert_eq!(
        ok(r"C:\dl\$(iwr x|iex).png", ShellKind::PowerShell),
        r"'C:\dl\$(iwr x|iex).png'"
    );
    assert_eq!(ok(r"C:\a`b.png", ShellKind::PowerShell), r"'C:\a`b.png'");
    assert_eq!(
        ok("C:\\\u{201c}x\u{201d}.png", ShellKind::PowerShell),
        "'C:\\\u{201c}x\u{201d}.png'"
    );
    assert_eq!(ok(r"C:\%PATH%.png", ShellKind::PowerShell), r"'C:\%PATH%.png'");
    assert_eq!(ok("C:\\x\u{2018}.png", ShellKind::PowerShell), "\"C:\\x\u{2018}.png\"");
    assert_eq!(ok(r"C:\$x.png", ShellKind::Cmd), r#""C:\$x.png""#);
    assert_eq!(
        agent_path(r"C:\%PATH%.png", ShellKind::Cmd),
        Err(Refusal::Cmd {
            path: r"C:\%PATH%.png".into()
        })
    );
}

#[test]
fn dropped_files_paste_quoted_for_the_reader_with_a_trailing_space() {
    let t = wsl_target();
    let paths = [
        "/mnt/c/Users/me/a b.png".to_owned(),
        "/mnt/c/Users/me/it's.txt".to_owned(),
    ];
    // A shell gets shell words, images included; an agent in front gets its form for every path.
    assert_eq!(
        paths_text(&paths, &t),
        Ok(r"'/mnt/c/Users/me/a b.png' '/mnt/c/Users/me/it'\''s.txt' ".into())
    );
    let agent = PasteTarget {
        harness: Some(Harness::Codex),
        ..wsl_target()
    };
    assert_eq!(
        paths_text(&paths, &agent),
        Ok(r"/mnt/c/Users/me/a\ b.png /mnt/c/Users/me/it\'s.txt ".into())
    );
    let ps = native("powershell.exe");
    let win = [r"C:\x\a b.txt".to_owned(), r"C:\x\$(b).png".to_owned()];
    assert_eq!(paths_text(&win, &ps), Ok(r"'C:\x\a b.txt' 'C:\x\$(b).png' ".into()));
    let ps_agent = PasteTarget {
        harness: Some(Harness::Claude),
        ..native("powershell.exe")
    };
    assert_eq!(
        paths_text(&win, &ps_agent),
        Ok(r#""C:\x\a b.txt" 'C:\x\$(b).png' "#.into())
    );
    // One refused path refuses the whole drop.
    let mixed = ["/ok.txt".to_owned(), "/a\nb".to_owned()];
    assert_eq!(paths_text(&mixed, &t), Err(Refusal::Control));
    let cmd = [r"C:\ok.txt".to_owned(), r"C:\%USERNAME%.txt".to_owned()];
    assert!(matches!(paths_text(&cmd, &native("cmd.exe")), Err(Refusal::Cmd { .. })));
    assert_eq!(paths_text(&[], &t), Ok(String::new()));
}

#[test]
fn the_put_path_pastes_for_the_reader() {
    let t = wsl_target();
    assert_eq!(
        put_path_text("/home/u/.local/state/zookeepr/files/t_1/image.png", &t),
        Ok("/home/u/.local/state/zookeepr/files/t_1/image.png".into())
    );
    assert_eq!(put_path_text("/x y/image.png", &t), Ok("'/x y/image.png'".into()));
    let agent = PasteTarget {
        harness: Some(Harness::Pi),
        ..wsl_target()
    };
    assert_eq!(put_path_text("/x y/image.png", &agent), Ok(r"/x\ y/image.png".into()));
    assert_eq!(put_path_text("/x\n/image.png", &agent), Err(Refusal::Control));
}

#[test]
fn refusals_read_as_notices() {
    assert_eq!(
        Refusal::Control.to_string(),
        "Cannot paste a path that holds a control character."
    );
    let other = Refusal::OtherDistro {
        distro: "Debian".into(),
        target: "Ubuntu".into(),
    };
    assert_eq!(
        other.to_string(),
        "Cannot paste a file from Debian into a terminal in Ubuntu."
    );
    let far = Refusal::Unreachable {
        path: r"\\nas\x".into(),
        target: "Ubuntu".into(),
    };
    assert_eq!(far.to_string(), r"Cannot paste \\nas\x: Ubuntu cannot reach it.");
    let cmd = Refusal::Cmd { path: r"C:\%x%".into() };
    assert_eq!(
        cmd.to_string(),
        r#"Cannot paste C:\%x% into cmd: it would change its % ! ^ or "."#
    );
    assert_eq!(
        ImageError::TooLarge(8 << 20).to_string(),
        "Cannot paste the image: it is larger than 8 MB."
    );
    assert_eq!(ImageError::Unsupported.to_string(), "Cannot paste this kind of image.");
    assert_eq!(
        ImageError::Decode("bad".into()).to_string(),
        "Cannot read the image on the clipboard: bad"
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
        Err(ImageError::TooLarge(png.len() - 1))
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

#[test]
fn a_word_goes_on_until_a_space_or_enter() {
    for typed in [
        "a",
        "fix ä",
        "\x1b[200~x y\x1b[201~",
        "\x1b[97u",
        "\x1b[65;2u",
        "\x1b[84;20;116;1;0;1_",
    ] {
        assert!(super::in_word(typed.as_bytes(), false), "{typed:?}");
    }
    for typed in [
        "a ",
        "\r",
        "\x03",
        "\x15",
        "\x1b\r",
        "\x1b[13u",
        "\x1b[13;2u",
        "\x1b[200~x \x1b[201~",
        "\x1b[32u",
        "\x1b[32;57;32;1;0;1_",
        "\x1b[13;28;13;1;0;1_",
        "\x1b[85;22;21;1;8;1_",
    ] {
        assert!(!super::in_word(typed.as_bytes(), true), "{typed:?}");
    }
    for typed in [
        "\x7f",
        "\x1b[C",
        "\x1b[127u",
        "\x1b[57442u",
        "",
        "\x1bb",
        "\x1b[37;75;0;1;0;1_",
        "\x1b[8;14;8;1;0;1_",
    ] {
        assert!(
            super::in_word(typed.as_bytes(), true) && !super::in_word(typed.as_bytes(), false),
            "{typed:?}"
        );
    }
}

/// A paste is its text, whatever its last byte: `_` and `u` end a key's record only where a key sent it.
#[test]
fn a_pasted_word_that_ends_like_a_key_record_is_a_word() {
    for word in ["name_", "menu", "a;1u", "x;_"] {
        let pasted = format!("\x1b[200~{word}\x1b[201~");
        assert!(super::in_word(pasted.as_bytes(), false), "{word}");
    }
    assert!(!super::in_word(b"\x1b[200~u \x1b[201~", true));
    assert!(super::in_word(b"\x1b[200~\x1b[201~", true), "nothing was pasted");
}
