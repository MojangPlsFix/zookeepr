//! The layout's helpers: `state_dir`/`config_dir` agree with `resolve` without OS facts, the path helpers, `Env`
//! values and the error messages.

use zookeepr_proto::layout::{
    Env, LayoutError, Platform, SOCKET_MAX_BYTES, Untrusted, absolutize, config_dir, hash8, is_absolute, normalize,
    state_dir,
};

use super::{Fake, home_env, p, run};

#[test]
fn state_dir_equals_layout_state_without_facts() {
    // The app's `ui.json` directory (M1.U3): the same value `resolve` reports, for every root rule.
    let cases = [
        (
            Platform::Linux,
            Env::new().with("ZOOKEEPR_HOME", "./a/../h/"),
            "/work/h/state",
        ),
        (Platform::Linux, home_env(), "/home/u/.local/state/zookeepr"),
        (
            Platform::Linux,
            home_env().with("XDG_STATE_HOME", "/xs"),
            "/xs/zookeepr",
        ),
        (Platform::Linux, home_env().with("ZOOKEEPR_STATE_DIR", "st"), "/work/st"),
        (Platform::Wsl, home_env(), "/home/u/.local/state/zookeepr"),
        (
            Platform::Windows,
            Env::new()
                .with("USERPROFILE", "C:\\Users\\u")
                .with("APPDATA", "C:\\Users\\u\\AppData\\Roaming")
                .with("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local"),
            "C:\\Users\\u\\AppData\\Local\\zookeepr",
        ),
    ];
    for (platform, env, want) in cases {
        let cwd = if platform == Platform::Windows {
            "C:\\work"
        } else {
            "/work"
        };
        let state = state_dir(platform, &env, cwd).expect("state dir");
        assert_eq!(state, p(want), "{platform:?} {env:?}");
        assert_eq!(state, run(platform, &env, &Fake::default()).expect("layout").state);
    }
    // A missing root variable is the same error as `resolve`'s.
    assert_eq!(
        state_dir(Platform::Linux, &Env::new(), "/work"),
        Err(LayoutError::MissingVar("HOME"))
    );
    // A socket that `resolve` refuses does not hide the state dir.
    let long = format!("/{}", "h".repeat(SOCKET_MAX_BYTES));
    let env = Env::new().with("ZOOKEEPR_HOME", &long);
    assert!(matches!(
        run(Platform::Linux, &env, &Fake::default()),
        Err(LayoutError::SocketTooLong { .. })
    ));
    assert_eq!(
        state_dir(Platform::Linux, &env, "/work"),
        Ok(p(&format!("{long}/state")))
    );
}

#[test]
fn config_dir_equals_layout_config_without_facts() {
    // The app's `config.toml` directory (M1.U24 reads `app.start_at_login`): the same value `resolve` reports.
    let cases = [
        (
            Platform::Linux,
            Env::new().with("ZOOKEEPR_HOME", "./a/../h/"),
            "/work/h/config",
        ),
        (Platform::Linux, home_env(), "/home/u/.config/zookeepr"),
        (
            Platform::Linux,
            home_env().with("XDG_CONFIG_HOME", "/xc"),
            "/xc/zookeepr",
        ),
        (
            Platform::Windows,
            Env::new()
                .with("USERPROFILE", "C:\\Users\\u")
                .with("APPDATA", "C:\\Users\\u\\AppData\\Roaming")
                .with("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local"),
            "C:\\Users\\u\\AppData\\Roaming\\zookeepr",
        ),
    ];
    for (platform, env, want) in cases {
        let cwd = if platform == Platform::Windows {
            "C:\\work"
        } else {
            "/work"
        };
        let config = config_dir(platform, &env, cwd).expect("config dir");
        assert_eq!(config, p(want), "{platform:?} {env:?}");
        assert_eq!(config, run(platform, &env, &Fake::default()).expect("layout").config);
    }
    assert_eq!(
        config_dir(Platform::Linux, &Env::new(), "/work"),
        Err(LayoutError::MissingVar("HOME"))
    );
}

#[test]
fn path_helpers() {
    use Platform::{Linux, Windows, Wsl};
    assert!(is_absolute(Linux, "/a") && is_absolute(Wsl, "/"));
    assert!(!is_absolute(Linux, "a/b") && !is_absolute(Linux, "C:\\a") && !is_absolute(Linux, ""));
    assert!(is_absolute(Windows, "C:\\a") && is_absolute(Windows, "c:/a") && is_absolute(Windows, "\\\\srv\\s"));
    assert!(is_absolute(Windows, "//srv/s"));
    assert!(!is_absolute(Windows, "C:a") && !is_absolute(Windows, "\\a") && !is_absolute(Windows, "a\\b"));
    assert!(!is_absolute(Windows, "1:\\a") && !is_absolute(Windows, "C") && !is_absolute(Windows, ""));

    assert_eq!(normalize(Linux, "/a//b/./c/../d/"), "/a/b/d");
    assert_eq!(normalize(Linux, "/../a"), "/a");
    assert_eq!(normalize(Linux, "/"), "/");
    assert_eq!(
        normalize(Linux, "a\\b"),
        "a\\b",
        "backslash is not a separator on Linux"
    );
    assert_eq!(normalize(Windows, "C:/a\\\\b\\"), "C:\\a\\b");
    assert_eq!(normalize(Windows, "//srv/share/x"), "\\\\srv\\share\\x");
    assert_eq!(normalize(Windows, "\\a"), "\\a");
    assert_eq!(
        normalize(Windows, "C:\\..\\x"),
        "C:\\x",
        "the drive is a root, not a component"
    );
    assert_eq!(normalize(Windows, "1:\\..\\x"), "x", "only letters are drives");
    assert_eq!(normalize(Linux, "a:/b"), "a:/b", "no drives on Linux");

    assert_eq!(absolutize(Linux, "/w", "x/y"), "/w/x/y");
    assert_eq!(absolutize(Linux, "/w", "/x/../y"), "/y");
    assert_eq!(absolutize(Windows, "C:\\w", "x/y"), "C:\\w\\x\\y");
    assert_eq!(absolutize(Windows, "C:\\w", "D:\\y"), "D:\\y");

    assert_eq!(hash8(""), "811c9dc5");
    assert_eq!(hash8("a"), "e40c292c");
    assert_eq!(hash8("foobar"), "bf9cf968");

    assert_eq!(Platform::detect(true, Some("Ubuntu")), Windows);
    assert_eq!(Platform::detect(false, Some("Ubuntu")), Wsl);
    assert_eq!(Platform::detect(false, Some("")), Linux);
    assert_eq!(Platform::detect(false, None), Linux);
}

#[test]
fn env_values() {
    let env = Env::new().with("A", "1").with("B", "");
    assert_eq!(env.get("A"), Some("1"));
    assert_eq!(env.get("B"), None, "empty counts as unset");
    assert_eq!(env.get("C"), None);
    assert_eq!(env.without("A").get("A"), None);
    assert_eq!(env.get("A"), Some("1"), "without copies");
}

#[test]
fn error_messages_name_the_problem() {
    let cases = [
        (LayoutError::MissingVar("HOME"), "$HOME must be set to an absolute path"),
        (
            LayoutError::NotUnicode("ZOOKEEPR_HOME"),
            "$ZOOKEEPR_HOME is not valid Unicode",
        ),
        (
            LayoutError::SocketOnDrvfs {
                path: "/mnt/c/s".into(),
            },
            "socket path /mnt/c/s is on drvfs/9p; sockets must be on a Linux filesystem",
        ),
        (
            LayoutError::UntrustedRunDir {
                path: "/r".into(),
                reason: Untrusted::NotDir,
            },
            "run dir /r is not a directory",
        ),
        (
            LayoutError::UntrustedRunDir {
                path: "/r".into(),
                reason: Untrusted::Owner {
                    found: 0,
                    expected: 1000,
                },
            },
            "run dir /r is owned by uid 0, expected 1000",
        ),
        (
            LayoutError::UntrustedRunDir {
                path: "/r".into(),
                reason: Untrusted::Mode(0o040_755),
            },
            "run dir /r has mode 0755, expected 0700",
        ),
        (
            LayoutError::UntrustedRunDir {
                path: "/r".into(),
                reason: Untrusted::Acl,
            },
            "run dir /r is not private to this user: its owner or DACL lets others in",
        ),
        (
            LayoutError::UncRoot {
                path: "\\\\wsl$\\x".into(),
            },
            "root \\\\wsl$\\x is a UNC path; roots must be local to the environment",
        ),
        (
            LayoutError::Io {
                path: "/p".into(),
                error: "denied".into(),
            },
            "/p: denied",
        ),
        (
            LayoutError::SocketTooLong {
                path: "/s".into(),
                bytes: 107,
            },
            "socket path /s is 107 bytes (108 with the NUL terminator); the limit is 106 bytes",
        ),
    ];
    for (e, text) in cases {
        assert_eq!(e.to_string(), text);
    }
}

/// AC-ENV-15: snapshot file names are `native.json`, `ssh-<key>.json` or `wsl-<hash8>.json` of the lowercased registration GUID,
/// else of the lowercased distro name; never the logical id, so never a `:`.
#[test]
fn env_snapshot_filenames() {
    use zookeepr_proto::layout::{ENVS_DIR, env_snapshot_file};
    use zookeepr_proto::model::EnvId;
    let ubuntu = EnvId::Wsl("Ubuntu".into());
    let guid = "{0F1E2D3C-AAAA-4BBB-8CCC-0123456789AB}";
    let cases = [
        (env_snapshot_file(&EnvId::Native, None), "native.json".to_owned()),
        (env_snapshot_file(&EnvId::Native, Some(guid)), "native.json".to_owned()),
        (
            env_snapshot_file(&ubuntu, Some(guid)),
            format!("wsl-{}.json", hash8(&guid.to_lowercase())),
        ),
        (
            env_snapshot_file(&ubuntu, None),
            format!("wsl-{}.json", hash8("ubuntu")),
        ),
    ];
    for (got, want) in &cases {
        assert_eq!(got, want);
        assert!(!got.contains(':'), "{got}");
        let stem = got.strip_suffix(".json").expect(".json");
        let wsl = stem
            .strip_prefix("wsl-")
            .is_some_and(|h| h.len() == 8 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert!(
            stem == "native" || wsl,
            "{got} matches ^(native|wsl-[0-9a-f]{{8}})\\.json$"
        );
    }
    let server: EnvId = "ssh:build-2".parse().expect("a server's id");
    assert_eq!(env_snapshot_file(&server, None), "ssh-build-2.json");
    // The case of the GUID or name never changes the file; the GUID wins over the name.
    assert_eq!(env_snapshot_file(&ubuntu, Some(&guid.to_lowercase())), cases[2].0);
    assert_eq!(env_snapshot_file(&EnvId::Wsl("UBUNTU".into()), None), cases[3].0);
    assert_ne!(cases[2].0, cases[3].0);
    assert_eq!(ENVS_DIR, "envs");
}
