use super::*;
use crate::vm::wsl_id::DEFAULT_AUTOMOUNT_ROOT;
use std::cell::{Cell, RefCell};

fn utf16(text: &str, bom: bool) -> Vec<u8> {
    let units: Vec<u16> = if bom {
        std::iter::once(0xfeff).chain(text.encode_utf16()).collect()
    } else {
        text.encode_utf16().collect()
    };
    units.into_iter().flat_map(u16::to_le_bytes).collect()
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

// ------------------------------------------------------------------ discovery

const GUID1: &str = "{11111111-1111-1111-1111-111111111111}";
const GUID2: &str = "{22222222-2222-2222-2222-222222222222}";
const GUID3: &str = "{33333333-3333-3333-3333-333333333333}";
const GUID4: &str = "{44444444-4444-4444-4444-444444444444}";
const GUID5: &str = "{55555555-5555-5555-5555-555555555555}";

fn key(guid: &str, name: &str, version: u32) -> LxssKey {
    LxssKey {
        guid: guid.to_owned(),
        name: Some(name.to_owned()),
        version: Some(version),
        state: Some(1),
        run_oobe: None,
    }
}

/// The AC-WSL-20 registry.
fn ac20_lxss() -> Lxss {
    Lxss {
        default_guid: Some(GUID1.to_owned()),
        subkeys: vec![
            key(GUID1, "Ubuntu", 2),
            key(GUID2, "docker-desktop", 2),
            key(GUID3, "docker-desktop-data", 2),
            key(GUID4, "Debian", 1),
            key(GUID5, "my-docker-desktop", 2),
        ],
    }
}

#[derive(Default)]
struct FakeHost {
    lxss: Option<Lxss>,
    service: bool,
    quiet: Option<Result<Vec<u8>, String>>,
    running: Option<Result<Vec<u8>, String>>,
    /// Every `wsl.exe` invocation, as the spawn recorder would see it.
    spawns: RefCell<Vec<&'static str>>,
    service_checks: Cell<u32>,
}

impl WslHost for FakeHost {
    fn read_lxss(&self) -> Option<Lxss> {
        self.lxss.clone()
    }
    fn service_present(&self) -> bool {
        self.service_checks.set(self.service_checks.get() + 1);
        self.service
    }
    fn list_quiet(&self) -> Result<Vec<u8>, String> {
        self.spawns.borrow_mut().push("-l -q");
        self.quiet.clone().unwrap_or_else(|| Err("no output".into()))
    }
    fn list_running(&self) -> Result<Vec<u8>, String> {
        self.spawns.borrow_mut().push("-l --running -q");
        self.running.clone().unwrap_or_else(|| Err("no output".into()))
    }
}

#[test]
fn registry_lists_user_distros_filters_docker_desktop() {
    let host = FakeHost {
        lxss: Some(ac20_lxss()),
        ..FakeHost::default()
    };
    let d = discover(&host, &[]);
    assert_eq!(d.source, Source::Registry);
    assert_eq!(d.error, None);
    let got: Vec<(String, Option<&str>, bool)> = d
        .distros
        .iter()
        .map(|x| (x.env_id(), x.guid.as_deref(), x.is_default))
        .collect();
    assert_eq!(
        got,
        vec![
            ("wsl:Ubuntu".to_owned(), Some(GUID1), true),
            ("wsl:Debian".to_owned(), Some(GUID4), false),
            ("wsl:my-docker-desktop".to_owned(), Some(GUID5), false),
        ]
    );
    assert_eq!(d.distros[0].version, Some(2));
    assert_eq!(d.distros[1].version, Some(1));
    assert!(d.distros.iter().all(|x| x.state == DistroState::Unknown));
    assert_eq!(d.default_distro().map(|x| x.name.as_str()), Some("Ubuntu"));
    assert!(host.spawns.borrow().is_empty(), "registry discovery spawns nothing");
    assert_eq!(host.service_checks.get(), 0);
}

/// The rail sees a running distro as usable and every other one as stopped: an unknown state is never
/// resolved by booting it (D37).
#[test]
fn rail_distros_map_running_to_connected_and_the_rest_to_stopped() {
    let distro = |name: &str, state| Distro {
        name: name.to_owned(),
        guid: None,
        version: None,
        is_default: false,
        state,
        setting_up: false,
    };
    let got = rail_distros(&[
        distro("Ubuntu", DistroState::Running),
        distro("Debian", DistroState::Stopped),
        distro("Arch", DistroState::Unknown),
    ]);
    let want = [
        ("Ubuntu", rail::EnvState::Connected),
        ("Debian", rail::EnvState::Stopped),
        ("Arch", rail::EnvState::Stopped),
    ]
    .map(|(name, state)| rail::Distro {
        name: name.to_owned(),
        state,
        guid: None,
    });
    assert_eq!(got, want);
}

#[test]
fn default_moves_first_and_matches_guid_case_insensitively() {
    let lxss = Lxss {
        default_guid: Some(GUID4.to_ascii_uppercase()),
        subkeys: vec![key(GUID1, "Ubuntu", 2), key(GUID4, "Debian", 2)],
    };
    let r = registrations(&lxss);
    assert_eq!(r[0].name, "Debian");
    assert!(r[0].is_default);
    assert!(!r[1].is_default);
    assert_eq!(r[1].name, "Ubuntu");
}

#[test]
fn no_default_value_means_no_default_and_registry_order() {
    let lxss = Lxss {
        default_guid: None,
        subkeys: vec![key(GUID1, "Ubuntu", 2), key(GUID4, "Debian", 2)],
    };
    let r = registrations(&lxss);
    assert_eq!(
        r.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
        ["Ubuntu", "Debian"]
    );
    assert!(r.iter().all(|d| !d.is_default));
    let host = FakeHost {
        lxss: Some(lxss),
        ..FakeHost::default()
    };
    assert!(discover(&host, &[]).default_distro().is_none());
}

#[test]
fn subkeys_without_a_name_are_skipped() {
    let lxss = Lxss {
        default_guid: None,
        subkeys: vec![
            LxssKey {
                name: None,
                ..key(GUID1, "Ubuntu", 2)
            },
            key(GUID2, "", 2),
            key(GUID4, "Debian", 2),
        ],
    };
    let r = registrations(&lxss);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].name, "Debian");
}

/// AC-WSL-59: a registration still installing or uninstalling is not a distro yet, at start and later; the
/// readings of a running app leave `docker-desktop*` out, say which distros are in their first-run setup, spawn
/// nothing, and say nothing when the key cannot be read.
#[test]
fn readings_list_installed_registrations_only() {
    let with = |guid, name, state, run_oobe| LxssKey {
        state,
        run_oobe,
        ..key(guid, name, 2)
    };
    let host = FakeHost {
        lxss: Some(Lxss {
            default_guid: None,
            subkeys: vec![
                with(GUID1, "Installing", Some(3), Some(1)),
                with(GUID2, "Uninstalling", Some(4), None),
                with(GUID3, "docker-desktop", Some(1), None),
                with(GUID4, "Fresh", Some(1), Some(1)),
                with(GUID5, "Old", None, Some(0)),
            ],
        }),
        ..FakeHost::default()
    };
    let read = registered(&host).expect("a readable key");
    let got: Vec<(&str, &str, bool)> = read
        .iter()
        .map(|r| (r.name.as_str(), r.guid.as_str(), r.setting_up))
        .collect();
    assert_eq!(got, [("Fresh", GUID4, true), ("Old", GUID5, false)]);
    let found = discover(&host, &[]).distros;
    let ids: Vec<String> = found.iter().map(Distro::env_id).collect();
    assert_eq!(ids, ["wsl:Fresh", "wsl:Old"]);
    // The app's start knows of the setup too, before the first reading.
    let list = distro_list(&found);
    assert_eq!(list.distros(), rail_distros(&found));
    assert!(list.setting_up("Fresh") && !list.setting_up("Old"));
    assert!(host.spawns.borrow().is_empty());
    assert_eq!(registered(&FakeHost::default()), None);
}

#[test]
fn config_hidden_envs() {
    let host = FakeHost {
        lxss: Some(ac20_lxss()),
        ..FakeHost::default()
    };
    let ids = |d: &Discovery| d.distros.iter().map(Distro::env_id).collect::<Vec<_>>();
    let hidden = strs(&["wsl:Debian"]);
    assert_eq!(ids(&discover(&host, &hidden)), ["wsl:Ubuntu", "wsl:my-docker-desktop"]);
    assert_eq!(
        ids(&discover(&host, &[])),
        ["wsl:Ubuntu", "wsl:Debian", "wsl:my-docker-desktop"]
    );
    // docker-desktop* stays hidden with an unrelated hidden entry too.
    assert_eq!(
        ids(&discover(&host, &strs(&["wsl:my-docker-desktop"]))),
        ["wsl:Ubuntu", "wsl:Debian"]
    );
    // Non-wsl ids and a bare name hide nothing; an id matches case-insensitively like `wsl -d`.
    assert_eq!(ids(&discover(&host, &strs(&["native", "Debian", "wsl:"]))).len(), 3);
    assert_eq!(ids(&discover(&host, &strs(&["wsl:debian"]))).len(), 2);
}

#[test]
fn wsl_absent_no_spawn() {
    let host = FakeHost::default();
    let d = discover(&host, &[]);
    assert_eq!(d.source, Source::Absent);
    assert!(d.distros.is_empty());
    assert_eq!(d.error, None);
    assert!(host.spawns.borrow().is_empty());
    assert_eq!(host.service_checks.get(), 1);
}

#[test]
fn empty_registry_key_is_not_absent_and_does_not_fall_back() {
    let host = FakeHost {
        lxss: Some(Lxss::default()),
        service: true,
        ..FakeHost::default()
    };
    let d = discover(&host, &[]);
    assert_eq!(d.source, Source::Registry);
    assert!(d.distros.is_empty());
    assert!(host.spawns.borrow().is_empty());
}

#[test]
fn fallback_decodes_utf16_and_utf8() {
    let text = "Ubuntü-22.04\r\nDebian\r\n";
    for bytes in [utf16(text, true), utf16(text, false), text.as_bytes().to_vec()] {
        assert_eq!(parse_list_quiet(&bytes), ["Ubuntü-22.04", "Debian"]);
        let host = FakeHost {
            service: true,
            quiet: Some(Ok(bytes)),
            ..FakeHost::default()
        };
        let d = discover(&host, &[]);
        assert_eq!(d.source, Source::WslExe);
        assert_eq!(d.error, None);
        let names: Vec<&str> = d.distros.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Ubuntü-22.04", "Debian"]);
        assert!(names.iter().all(|n| !n.contains(['\0', '\r', '\u{feff}'])));
        assert_eq!(*host.spawns.borrow(), ["-l -q"]);
        assert!(d.distros[0].is_default && !d.distros[1].is_default);
        assert!(d.distros.iter().all(|x| x.guid.is_none() && x.version.is_none()));
    }
}

#[test]
fn fallback_filters_and_hides_and_default_may_be_filtered_out() {
    let host = FakeHost {
        service: true,
        quiet: Some(Ok(b"docker-desktop\r\nUbuntu\r\nDebian\r\n".to_vec())),
        ..FakeHost::default()
    };
    let d = discover(&host, &strs(&["wsl:Debian"]));
    assert_eq!(d.distros.len(), 1);
    assert_eq!(d.distros[0].name, "Ubuntu");
    assert!(!d.distros[0].is_default, "the default was docker-desktop");
    assert!(d.default_distro().is_none());
}

#[test]
fn fallback_failure_yields_no_environments_and_an_error() {
    let host = FakeHost {
        service: true,
        quiet: Some(Err("wsl.exe -l -q timed out after 5s".into())),
        ..FakeHost::default()
    };
    let d = discover(&host, &[]);
    assert_eq!(d.source, Source::WslExe);
    assert!(d.distros.is_empty());
    assert_eq!(d.error.as_deref(), Some("wsl.exe -l -q timed out after 5s"));
}

#[test]
fn decode_output_handles_every_encoding() {
    assert_eq!(decode_output(b""), "");
    assert_eq!(decode_output(b"a"), "a");
    assert_eq!(decode_output(b"Ubuntu\r\n"), "Ubuntu\n");
    assert_eq!(decode_output(&utf16("Ubuntu\r\n日本語\r\n", true)), "Ubuntu\n日本語\n");
    assert_eq!(decode_output(&utf16("Ubuntu\r\n日本語\r\n", false)), "Ubuntu\n日本語\n");
    assert_eq!(decode_output("日本語\r\n".as_bytes()), "日本語\n");
    assert_eq!(decode_output("\u{feff}Ubuntu".as_bytes()), "Ubuntu");
    // BOM only.
    assert_eq!(decode_output(&[0xFF, 0xFE]), "");
    // UTF-8 with stray NULs loses them.
    assert_eq!(decode_output(b"Ub\0untu"), "Ubuntu");
    // Two-byte even-length UTF-16 without BOM.
    assert_eq!(decode_output(&utf16("ab", false)), "ab");
    // Even-length UTF-8 that is not UTF-16 (no zero high bytes).
    assert_eq!(decode_output(b"abcd"), "abcd");
    // Exactly half of the high bytes zero still counts as UTF-16 (CJK mixed with ASCII).
    assert_eq!(decode_output(&utf16("日a", false)), "日a");
}

#[test]
fn list_quiet_skips_blank_lines_and_trims() {
    assert_eq!(parse_list_quiet(b"\r\n  Ubuntu  \r\n\r\nDebian"), ["Ubuntu", "Debian"]);
    assert!(parse_list_quiet(b"").is_empty());
    assert!(parse_list_quiet(b"\r\n \r\n").is_empty());
}

#[test]
fn verbose_list_parses_state_default_and_version() {
    let text = "  NAME              STATE           VERSION\r\n\
                * Ubuntu            Running         2\r\n\
                  Debian            Stopped         1\r\n\
                  Alpine            Installing      2\r\n\
                  with space        Running         2\r\n\
                  a b c             Stopped         1\r\n";
    let rows = parse_list_verbose(text.as_bytes());
    assert_eq!(
        rows,
        vec![
            VerboseEntry {
                name: "Ubuntu".into(),
                is_default: true,
                state: DistroState::Running,
                version: 2
            },
            VerboseEntry {
                name: "Debian".into(),
                is_default: false,
                state: DistroState::Stopped,
                version: 1
            },
            VerboseEntry {
                name: "Alpine".into(),
                is_default: false,
                state: DistroState::Unknown,
                version: 2
            },
            VerboseEntry {
                name: "with space".into(),
                is_default: false,
                state: DistroState::Running,
                version: 2
            },
            VerboseEntry {
                name: "a b c".into(),
                is_default: false,
                state: DistroState::Stopped,
                version: 1
            },
        ]
    );
    assert_eq!(parse_list_verbose(&utf16(text, true)), rows);
    // Two columns only, or a message line, is not a row.
    assert!(parse_list_verbose(b"Ubuntu 2\r\nThere are no running distributions.\r\n").is_empty());
    // `*` alone and a row with a `*` but too few fields.
    assert!(parse_list_verbose(b"* Ubuntu 2\r\n").is_empty());
}

fn two_distros() -> Vec<Distro> {
    from_quiet_list(strs(&["Ubuntu", "Debian"]))
}

#[test]
fn running_state_marks_listed_running_and_others_stopped() {
    let mut d = two_distros();
    apply_running(&mut d, &strs(&["debian"]));
    assert_eq!(d[0].state, DistroState::Stopped);
    assert_eq!(d[1].state, DistroState::Running);
    apply_running(&mut d, &[]);
    assert!(d.iter().all(|x| x.state == DistroState::Stopped));
}

#[test]
fn verbose_state_applies_by_name_and_missing_rows_are_unknown() {
    let mut d = two_distros();
    d[0].state = DistroState::Running;
    let rows = parse_list_verbose(b"  NAME STATE VERSION\r\n  debian Running 2\r\n");
    apply_verbose(&mut d, &rows);
    assert_eq!(d[0].state, DistroState::Unknown);
    assert_eq!(d[1].state, DistroState::Running);
}

#[test]
fn running_state_never_polled() {
    let host = FakeHost {
        lxss: Some(ac20_lxss()),
        running: Some(Ok(utf16("Debian\r\n", true))),
        ..FakeHost::default()
    };
    let mut d = discover(&host, &[]).distros;
    assert!(host.spawns.borrow().is_empty(), "discovery itself never lists running");
    refresh_running(&host, &mut d).unwrap();
    assert_eq!(*host.spawns.borrow(), ["-l --running -q"]);
    let states: Vec<_> = d.iter().map(|x| (x.name.as_str(), x.state)).collect();
    assert_eq!(
        states,
        [
            ("Ubuntu", DistroState::Stopped),
            ("Debian", DistroState::Running),
            ("my-docker-desktop", DistroState::Stopped)
        ]
    );
    // Each chooser open is exactly one more.
    refresh_running(&host, &mut d).unwrap();
    assert_eq!(host.spawns.borrow().len(), 2);
}

#[test]
fn refresh_running_with_nothing_to_classify_spawns_nothing() {
    let host = FakeHost::default();
    refresh_running(&host, &mut []).unwrap();
    assert!(host.spawns.borrow().is_empty());
}

#[test]
fn refresh_running_failure_makes_states_unknown() {
    let host = FakeHost {
        running: Some(Err("timed out".into())),
        ..FakeHost::default()
    };
    let mut d = two_distros();
    d[0].state = DistroState::Running;
    d[1].state = DistroState::Stopped;
    assert_eq!(refresh_running(&host, &mut d), Err("timed out".to_owned()));
    assert!(d.iter().all(|x| x.state == DistroState::Unknown));
}

// ------------------------------------------------------------------ paths

#[test]
fn project_paths_route_to_their_environment() {
    let route = |p: &str, selected: &str| project_target(p, selected);
    assert_eq!(
        route(r"\\wsl.localhost\Ubuntu\home\u\src\app", "native"),
        ("wsl:Ubuntu".to_owned(), "/home/u/src/app".to_owned())
    );
    assert_eq!(
        route(r"\\wsl$\Ubuntu-22.04\home\u", "wsl:Debian"),
        ("wsl:Ubuntu-22.04".to_owned(), "/home/u".to_owned())
    );
    for (path, selected) in [
        (r"C:\src\app", "wsl:Ubuntu"),
        ("c:/src", "wsl:Ubuntu"),
        (r"\\fileserver\share\app", "wsl:Ubuntu"),
        ("//fileserver/share", "wsl:Ubuntu"),
    ] {
        assert_eq!(route(path, selected), ("native".to_owned(), path.to_owned()), "{path}");
    }
    for path in ["/home/u/app", "relative", "1:/x", ":", ""] {
        assert_eq!(
            route(path, "wsl:Arch"),
            ("wsl:Arch".to_owned(), path.to_owned()),
            "{path:?}"
        );
    }
}

#[test]
fn unc_to_guest_path() {
    for p in [
        r"\\wsl.localhost\Ubuntu\home\u\app",
        r"\\wsl$\Ubuntu\home\u\app",
        r"\\?\UNC\wsl.localhost\Ubuntu\home\u\app",
        r"\\?\UNC\wsl$\Ubuntu\home\u\app",
        r"\\WSL.LOCALHOST\Ubuntu\home\u\app",
        r"\\?\unc\WSL$\Ubuntu\home\u\app",
        "//wsl.localhost/Ubuntu/home/u/app",
        r"\\wsl.localhost\Ubuntu\home\u\app\",
    ] {
        let loc = unc_to_guest(p).unwrap_or_else(|| panic!("{p}"));
        assert_eq!(loc.env_id(), "wsl:Ubuntu", "{p}");
        assert_eq!(loc.path, "/home/u/app", "{p}");
    }
    let loc = unc_to_guest(r"\\wsl.localhost\Ubuntu\home\u\проект x").unwrap();
    assert_eq!(loc.path, "/home/u/проект x");
    assert_eq!(unc_to_guest(r"\\wsl.localhost\Ubuntu").unwrap().path, "/");
    assert_eq!(unc_to_guest(r"\\wsl.localhost\Ubuntu\").unwrap().path, "/");
    assert_eq!(
        unc_to_guest(r"\\wsl$\ubuntu\home\\alice\.\x").unwrap().path,
        "/home/alice/x"
    );
    assert_eq!(unc_to_guest(r"\\wsl$\ubuntu\home").unwrap().distro, "ubuntu");
    for p in [
        r"\\wsl.localhost\",
        r"\\wsl.localhost",
        r"\\wsl.localhostx\Ubuntu\home",
        r"\\server\share\x",
        r"\\?\C:\Users\u",
        r"C:\Users\u",
        "/home/u",
        "",
        "wsl.localhost/Ubuntu/home",
        "é",
    ] {
        assert_eq!(unc_to_guest(p), None, "{p}");
    }
}

#[test]
fn guest_path_matches_only_the_active_distro() {
    assert_eq!(
        guest_path("/home/alice/O'Brien \\src ", "Ubuntu").as_deref(),
        Some("/home/alice/O'Brien \\src ")
    );
    assert_eq!(guest_path("/", "Ubuntu").as_deref(), Some("/"));
    assert_eq!(
        guest_path(r"\\wsl.localhost\Ubuntu\home\alice\repo", "Ubuntu").as_deref(),
        Some("/home/alice/repo")
    );
    assert_eq!(
        guest_path(r"\\wsl$\ubuntu\home\alice", "Ubuntu").as_deref(),
        Some("/home/alice")
    );
    assert_eq!(guest_path(r"\\wsl.localhost\Ubuntu", "Ubuntu").as_deref(), Some("/"));
    assert_eq!(
        guest_path(r"\\?\UNC\WSL.LOCALHOST\Ubuntu\home\alice", "Ubuntu").as_deref(),
        Some("/home/alice")
    );
    assert_eq!(guest_path(r"\\wsl.localhost\Debian\home\alice", "Ubuntu"), None);
    assert_eq!(guest_path(r"C:\Users\Alice Smith\project ", "Ubuntu"), None);
    assert_eq!(guest_path("//wsl.localhost-ish/x", "Ubuntu"), None);
    assert_eq!(guest_path("relative", "Ubuntu"), None);
}

#[test]
fn linux_drive_round_trip() {
    let root = DEFAULT_AUTOMOUNT_ROOT;
    for (linux, windows) in [
        ("/home/u/a b/проект", r"\\wsl.localhost\Ubuntu\home\u\a b\проект"),
        ("/mnt/c/Users/u", r"C:\Users\u"),
        ("/mnt/c", r"C:\"),
        ("/", r"\\wsl.localhost\Ubuntu\"),
        ("/mnt", r"\\wsl.localhost\Ubuntu\mnt"),
        ("/mnt/wsl/x", r"\\wsl.localhost\Ubuntu\mnt\wsl\x"),
        ("/mnt/cc/x", r"\\wsl.localhost\Ubuntu\mnt\cc\x"),
        ("/mnt/C/x", r"\\wsl.localhost\Ubuntu\mnt\C\x"),
        ("/mnt/1/x", r"\\wsl.localhost\Ubuntu\mnt\1\x"),
        ("/.brain/note.txt", r"\\wsl.localhost\Ubuntu\.brain\note.txt"),
        ("/home/.h/..x", r"\\wsl.localhost\Ubuntu\home\.h\..x"),
    ] {
        assert_eq!(linux_to_windows(linux, "Ubuntu", root).unwrap(), windows, "{linux}");
        assert_eq!(windows_to_linux(windows, "Ubuntu", root).unwrap(), linux, "{windows}");
    }
    assert_eq!(windows_to_linux(r"C:\x\y", "Ubuntu", root).unwrap(), "/mnt/c/x/y");
    assert_eq!(linux_to_windows("/mnt/c/x/y", "Ubuntu", root).unwrap(), r"C:\x\y");
    assert_eq!(windows_to_linux(r"C:\x\y", "Ubuntu", "/mnt").unwrap(), "/mnt/c/x/y");
}

#[test]
fn linux_to_windows_normalizes_noop_components() {
    let r = DEFAULT_AUTOMOUNT_ROOT;
    assert_eq!(
        linux_to_windows("/home/alice/./.brain//note.txt/", "Ubuntu", r).unwrap(),
        r"\\wsl.localhost\Ubuntu\home\alice\.brain\note.txt"
    );
    assert_eq!(
        linux_to_windows("/mnt/c/./Users//u/", "Ubuntu", r).unwrap(),
        r"C:\Users\u"
    );
}

#[test]
fn custom_automount_root_drives() {
    assert_eq!(linux_to_windows("/win/c/x/y", "Ubuntu", "/win/").unwrap(), r"C:\x\y");
    assert_eq!(linux_to_windows("/win/d", "Ubuntu", "/win").unwrap(), r"D:\");
    assert_eq!(windows_to_linux(r"C:\x\y", "Ubuntu", "/win/").unwrap(), "/win/c/x/y");
    // With a custom root, /mnt/c is an ordinary guest directory.
    assert_eq!(
        linux_to_windows("/mnt/c/Users/u", "Ubuntu", "/win/").unwrap(),
        r"\\wsl.localhost\Ubuntu\mnt\c\Users\u"
    );
    // Nested root, and the root directory itself is not a drive.
    assert_eq!(linux_to_windows("/a/b/e/p", "Ubuntu", "/a/b/").unwrap(), r"E:\p");
    assert_eq!(
        linux_to_windows("/win", "Ubuntu", "/win/").unwrap(),
        r"\\wsl.localhost\Ubuntu\win"
    );
    assert_eq!(
        linux_to_windows("/win/", "Ubuntu", "/win/").unwrap(),
        r"\\wsl.localhost\Ubuntu\win"
    );
    // A bare "/" root puts drives at the top.
    assert_eq!(linux_to_windows("/c/x", "Ubuntu", "/").unwrap(), r"C:\x");
    assert_eq!(windows_to_linux(r"C:\x", "Ubuntu", "/").unwrap(), "/c/x");
    assert_eq!(windows_to_linux(r"C:\", "Ubuntu", "/").unwrap(), "/c");
    assert_eq!(windows_to_linux(r"C:\", "Ubuntu", "/mnt/").unwrap(), "/mnt/c");
}

#[test]
fn automount_root_normalization() {
    assert_eq!(normalize_automount_root("/mnt/").unwrap(), "/mnt/");
    assert_eq!(normalize_automount_root("/mnt").unwrap(), "/mnt/");
    assert_eq!(normalize_automount_root("/win//").unwrap(), "/win/");
    assert_eq!(normalize_automount_root("/").unwrap(), "/");
    assert_eq!(normalize_automount_root("//").unwrap(), "/");
    assert_eq!(normalize_automount_root("/a/b").unwrap(), "/a/b/");
    for bad in ["", "mnt", "mnt/", r"/m\nt"] {
        assert_eq!(
            normalize_automount_root(bad),
            Err(PathError::BadAutomountRoot),
            "{bad:?}"
        );
    }
    assert_eq!(
        linux_to_windows("/x", "Ubuntu", "mnt"),
        Err(PathError::BadAutomountRoot)
    );
    assert_eq!(
        windows_to_linux(r"C:\x", "Ubuntu", "mnt"),
        Err(PathError::BadAutomountRoot)
    );
}

#[test]
fn refuses_dotdot_trailing_dot_space_backslash() {
    let r = DEFAULT_AUTOMOUNT_ROOT;
    for (path, err) in [
        (r"/home/alice/back\slash.txt", PathError::Backslash),
        (r"\home", PathError::NotLinuxAbsolute),
        ("/mnt/c/../c/note.txt", PathError::DotDot),
        ("/home/alice/..", PathError::DotDot),
        ("/../x", PathError::DotDot),
        ("/home/alice/note ", PathError::TrailingDotOrSpace),
        ("/home/alice/note.", PathError::TrailingDotOrSpace),
        ("/home/alice/dir./note", PathError::TrailingDotOrSpace),
        ("/home/alice/dir /note", PathError::TrailingDotOrSpace),
        ("/home/alice/...", PathError::TrailingDotOrSpace),
        ("/mnt/c/Users/u.", PathError::TrailingDotOrSpace),
        ("/mnt/c/a\\b", PathError::Backslash),
    ] {
        assert_eq!(linux_to_windows(path, "Ubuntu", r), Err(err), "{path}");
    }
    // Not Linux-absolute at all.
    for path in ["", "relative/x", "//wsl.localhost/x", "C:/x"] {
        assert_eq!(
            linux_to_windows(path, "Ubuntu", r),
            Err(PathError::NotLinuxAbsolute),
            "{path:?}"
        );
    }
    // Dot-prefixed and dot-containing names are fine.
    assert!(linux_to_windows("/home/a/.config/x.y/.z", "Ubuntu", r).is_ok());
    // Distro names that would escape the UNC share.
    for bad in ["", "a/b", r"a\b"] {
        assert_eq!(linux_to_windows("/x", bad, r), Err(PathError::BadDistro), "{bad:?}");
        assert_eq!(windows_to_linux(r"C:\x", bad, r), Err(PathError::BadDistro), "{bad:?}");
    }
}

#[test]
fn windows_to_linux_cases() {
    let r = DEFAULT_AUTOMOUNT_ROOT;
    let ok = |p: &str| windows_to_linux(p, "Ubuntu", r);
    // Linux input is already guest syntax and is returned untouched.
    assert_eq!(ok("/home/u/x ").unwrap(), "/home/u/x ");
    // UNC for the same distro (any case) and other forms.
    assert_eq!(ok(r"\\wsl$\UBUNTU\home\u").unwrap(), "/home/u");
    assert_eq!(ok(r"\\?\UNC\wsl.localhost\Ubuntu\home\u").unwrap(), "/home/u");
    assert_eq!(
        ok(r"\\wsl.localhost\Debian\home\u"),
        Err(PathError::ForeignDistro("Debian".into()))
    );
    assert_eq!(ok(r"\\server\share\x"), Err(PathError::UnsupportedUnc));
    assert_eq!(ok(r"\\?\UNC\server\share\x"), Err(PathError::UnsupportedUnc));
    // Drive forms.
    assert_eq!(
        ok(r"C:\Users\Alice Smith\project").unwrap(),
        "/mnt/c/Users/Alice Smith/project"
    );
    assert_eq!(ok("c:/x/y").unwrap(), "/mnt/c/x/y");
    assert_eq!(ok(r"D:\").unwrap(), "/mnt/d");
    assert_eq!(ok(r"\\?\C:\x\y").unwrap(), "/mnt/c/x/y");
    assert_eq!(ok(r"Z:\a\.\b\\c").unwrap(), "/mnt/z/a/b/c");
    assert_eq!(ok(r"C:\Users\u\проект").unwrap(), "/mnt/c/Users/u/проект");
    // Not absolute or not convertible.
    for p in ["", "relative", r"C:", r"C:x", r"1:\x", r"\x", "//", r"\\", "é:/x"] {
        assert!(ok(p).is_err(), "{p:?}");
    }
    assert_eq!(ok(r"C:x"), Err(PathError::NotWindowsAbsolute));
    assert_eq!(ok(r"1:\x"), Err(PathError::NotWindowsAbsolute));
}

#[test]
fn path_errors_display_distinct_messages() {
    let all = [
        PathError::NotLinuxAbsolute,
        PathError::DotDot,
        PathError::TrailingDotOrSpace,
        PathError::Backslash,
        PathError::BadDistro,
        PathError::BadAutomountRoot,
        PathError::NotWindowsAbsolute,
        PathError::UnsupportedUnc,
        PathError::ForeignDistro("Debian".into()),
    ];
    let msgs: Vec<String> = all.iter().map(ToString::to_string).collect();
    for (i, m) in msgs.iter().enumerate() {
        assert!(!m.is_empty());
        assert_eq!(msgs.iter().filter(|x| *x == m).count(), 1, "{i}: {m}");
    }
    assert!(msgs[8].contains("Debian"));
}

/// A distro's running state comes from one `-l --running -q` and matches its name case-insensitively; a failed
/// query is unknown, not stopped.
#[test]
fn distro_running_on_reads_one_running_list() {
    let host = FakeHost {
        running: Some(Ok(b"Ubuntu\nDebian\n".to_vec())),
        ..FakeHost::default()
    };
    assert_eq!(distro_running_on(&host, "debian"), Some(true));
    assert_eq!(distro_running_on(&host, "Arch"), Some(false));
    assert_eq!(*host.spawns.borrow(), vec!["-l --running -q", "-l --running -q"]);
    let failing = FakeHost::default();
    assert_eq!(distro_running_on(&failing, "Ubuntu"), None);
}
