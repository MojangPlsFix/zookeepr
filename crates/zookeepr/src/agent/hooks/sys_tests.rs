use std::fs;

use super::super::super::scratch::Scratch;
use super::*;

fn roots(base: &Path) -> Roots {
    super::super::roots(Some(base), Path::new("/nowhere"), &|_| None)
}

fn done(results: &[(Harness, Done)]) -> Vec<Done> {
    results.iter().map(|(_, done)| *done).collect()
}

/// The `trusted_hash` recorded in `config` for `key`.
fn trusted(config: &str, key: &str) -> Option<String> {
    let doc: toml_edit::DocumentMut = config.parse().unwrap();
    let entry = doc.get("hooks")?.get("state")?.get(key)?;
    entry.get("trusted_hash")?.as_str().map(str::to_owned)
}

/// The path of `hooks.json` in the Codex home `dir` as its trust keys name it when Codex canonicalizes it.
fn canonical_hooks(dir: &Path) -> PathBuf {
    plain(fs::canonicalize(dir).unwrap()).join("hooks.json")
}

#[test]
fn nothing_is_made_for_a_harness_never_run() {
    let tmp = Scratch::new("hooks-absent");
    let roots = roots(tmp.path());
    assert_eq!(done(&sync(&roots, Os::Unix, true, &[])), [Done::Absent; 4]);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    assert_eq!(done(&sync(&roots, Os::Unix, false, &[])), [Done::Absent; 4]);
}

#[test]
fn every_harness_gets_its_hook_once_and_loses_only_ours() {
    let tmp = Scratch::new("hooks-all");
    let roots = roots(tmp.path());
    fs::create_dir_all(&roots.claude).unwrap();
    fs::create_dir_all(&roots.codex).unwrap();
    fs::create_dir_all(roots.omp.as_ref().unwrap().parent().unwrap()).unwrap();
    fs::create_dir_all(roots.pi.parent().unwrap()).unwrap();
    let settings = "{\n  // mine\n  \"model\": \"opus\"\n}\n";
    fs::write(roots.claude.join("settings.json"), settings).unwrap();
    fs::write(roots.codex.join("config.toml"), "model = \"o4\" # mine\n").unwrap();

    assert_eq!(done(&sync(&roots, Os::Unix, true, &[])), [Done::Installed; 4]);
    let claude = fs::read_to_string(roots.claude.join("settings.json")).unwrap();
    assert!(
        claude.contains("// mine") && claude.contains("agent report-session claude"),
        "{claude}"
    );
    let hooks = fs::read_to_string(roots.codex.join("hooks.json")).unwrap();
    assert!(hooks.contains("agent report-session codex"), "{hooks}");
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    let key = codex::key(&canonical_hooks(&roots.codex), (0, 0));
    let hash = codex::hash(&super::super::command(Harness::Codex, Os::Unix));
    assert_eq!(trusted(&config, &key), Some(hash), "{config}");
    assert!(
        config.starts_with("model = \"o4\" # mine\n") && config.contains("hooks = true"),
        "{config}"
    );
    let omp = fs::read_to_string(roots.omp.as_ref().unwrap().join(ext::FILE)).unwrap();
    assert_eq!(omp, ext::text(Harness::Omp));
    assert_eq!(
        fs::read_to_string(roots.pi.join(ext::FILE)).unwrap(),
        ext::text(Harness::Pi)
    );

    // Idempotent.
    assert_eq!(done(&sync(&roots, Os::Unix, true, &[])), [Done::Kept; 4]);
    assert_eq!(fs::read_to_string(roots.codex.join("config.toml")).unwrap(), config);

    // Off: only ours goes.
    assert_eq!(done(&sync(&roots, Os::Unix, false, &[])), [Done::Removed; 4]);
    assert_eq!(
        fs::read_to_string(roots.claude.join("settings.json")).unwrap(),
        settings
    );
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    assert!(!config.contains("trusted_hash"), "{config}");
    assert!(!roots.pi.join(ext::FILE).exists());
    assert!(
        !fs::read_to_string(roots.codex.join("hooks.json"))
            .unwrap()
            .contains("report-session")
    );
    assert_eq!(done(&sync(&roots, Os::Unix, false, &[])), [Done::Absent; 4]);
}

#[test]
fn a_file_zookeepr_cannot_read_is_left_alone() {
    let tmp = Scratch::new("hooks-bad");
    let roots = roots(tmp.path());
    fs::create_dir_all(&roots.claude).unwrap();
    fs::create_dir_all(&roots.codex).unwrap();
    fs::create_dir_all(&roots.pi).unwrap();
    fs::write(roots.claude.join("settings.json"), "[1]").unwrap();
    fs::write(roots.codex.join("config.toml"), "= broken").unwrap();
    fs::write(roots.pi.join(ext::FILE), "// the user's own\n").unwrap();
    let results = sync(&roots, Os::Unix, true, &[]);
    assert_eq!(done(&results), [Done::Failed, Done::Failed, Done::Absent, Done::Failed]);
    assert_eq!(fs::read_to_string(roots.claude.join("settings.json")).unwrap(), "[1]");
    assert!(!roots.codex.join("hooks.json").exists(), "no hook without its trust");
    assert_eq!(
        fs::read_to_string(roots.pi.join(ext::FILE)).unwrap(),
        "// the user's own\n"
    );
    assert_eq!(done(&sync(&roots, Os::Unix, false, &[]))[3], Done::Failed);
}

#[test]
fn an_older_extension_of_ours_is_updated() {
    let tmp = Scratch::new("hooks-ext");
    let roots = roots(tmp.path());
    fs::create_dir_all(&roots.pi).unwrap();
    fs::write(
        roots.pi.join(ext::FILE),
        "// installed by zookeepr\n// ZOOKEEPR_INTEGRATION=pi\n// old\n",
    )
    .unwrap();
    assert_eq!(done(&sync(&roots, Os::Unix, true, &[]))[3], Done::Installed);
    assert_eq!(
        fs::read_to_string(roots.pi.join(ext::FILE)).unwrap(),
        ext::text(Harness::Pi)
    );
}

#[test]
fn the_notice_is_recorded_once() {
    let tmp = Scratch::new("hooks-notice");
    assert!(!noticed(tmp.path()));
    set_noticed(tmp.path());
    assert!(noticed(tmp.path()));
    set_noticed(&tmp.path().join("missing").join("dir"));
}

/// Codex canonicalizes only `CODEX_HOME`: a `~/.codex` reached through a symlinked home is trusted by the path as
/// written, or Codex would never run the hook.
#[cfg(unix)]
#[test]
fn codex_trust_names_the_default_home_as_written() {
    let tmp = Scratch::new("hooks-codex-link");
    let real = tmp.path().join("real");
    fs::create_dir_all(real.join(".codex")).unwrap();
    let home = tmp.path().join("home");
    std::os::unix::fs::symlink(&real, &home).unwrap();
    let roots = super::super::roots(None, &home, &|_| None);
    assert!(!roots.codex_canonical);
    assert_eq!(done(&sync(&roots, Os::Unix, true, &[]))[1], Done::Installed);
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    let key = codex::key(&home.join(".codex").join("hooks.json"), (0, 0));
    assert!(trusted(&config, &key).is_some(), "{config}");
}

#[test]
fn windows_canonical_paths_lose_their_verbatim_prefix() {
    assert_eq!(
        plain(PathBuf::from(r"\\?\C:\Users\u\.codex")),
        PathBuf::from(r"C:\Users\u\.codex")
    );
    assert_eq!(
        plain(PathBuf::from(r"\\?\UNC\srv\share\.codex")),
        PathBuf::from(r"\\srv\share\.codex")
    );
    assert_eq!(plain(PathBuf::from("/h/.codex")), PathBuf::from("/h/.codex"));
}

/// A dotfile manager's symlinked `settings.json` stays a link to the rewritten file, and a private file stays
/// private.
#[cfg(unix)]
#[test]
fn a_rewrite_keeps_the_symlink_and_the_files_mode() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = Scratch::new("hooks-link-mode");
    let roots = roots(tmp.path());
    fs::create_dir_all(&roots.claude).unwrap();
    fs::create_dir_all(&roots.codex).unwrap();
    let dotfiles = tmp.path().join("dotfiles");
    fs::create_dir_all(&dotfiles).unwrap();
    let real = dotfiles.join("settings.json");
    fs::write(&real, "{}\n").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
    let link = roots.claude.join("settings.json");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let config = roots.codex.join("config.toml");
    fs::write(&config, "model = \"o4\"\n").unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o640)).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;

    assert_eq!(done(&sync(&roots, Os::Unix, true, &[]))[..2], [Done::Installed; 2]);
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert!(fs::read_to_string(&real).unwrap().contains("report-session"));
    assert_eq!((mode(&real), mode(&config)), (0o600, 0o640));
    assert_eq!(mode(&roots.codex.join("hooks.json")), 0o600, "a new file is private");
    assert_eq!(done(&sync(&roots, Os::Unix, false, &[]))[..2], [Done::Removed; 2]);
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(&real).unwrap(), "{}\n");
    assert_eq!(mode(&real), 0o600);
    let names: Vec<_> = fs::read_dir(&dotfiles)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["settings.json"], "no temp file left");
    fs::remove_file(&real).unwrap();
    assert_eq!(
        done(&sync(&roots, Os::Unix, true, &[]))[0],
        Done::Failed,
        "a link to nothing"
    );
}

/// Codex keys trust by position: updating ours keeps the user's handler after it trusted, and removing ours moves
/// the user's trust down with it.
#[test]
fn the_users_codex_trust_follows_its_handler() {
    let tmp = Scratch::new("hooks-codex-shift");
    let roots = roots(tmp.path());
    fs::create_dir_all(&roots.codex).unwrap();
    let hooks_path = roots.codex.join("hooks.json");
    let theirs = "~/bin/greet";
    let text = serde_json::json!({"hooks": {"SessionStart": [
        {"matcher": "startup", "hooks": [{"type": "command", "command": "/old/zookeepr agent report-session codex"}]},
        {"hooks": [{"type": "command", "command": theirs}]}
    ]}});
    fs::write(&hooks_path, text.to_string()).unwrap();
    let canonical = canonical_hooks(&roots.codex);
    let key = |at| codex::key(&canonical, at);
    let user_hash = "sha256:theirs";
    fs::write(
        roots.codex.join("config.toml"),
        format!("[hooks.state.'{}']\ntrusted_hash = \"{user_hash}\"\n", key((1, 0))),
    )
    .unwrap();
    let trusted = |config: &str, at| trusted(config, &key(at));

    assert_eq!(done(&sync(&roots, Os::Unix, true, &[]))[1], Done::Installed);
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    let ours = codex::hash(&super::super::command(Harness::Codex, Os::Unix));
    assert_eq!(trusted(&config, (0, 0)), Some(ours), "{config}");
    assert_eq!(trusted(&config, (1, 0)).as_deref(), Some(user_hash), "{config}");

    assert_eq!(done(&sync(&roots, Os::Unix, false, &[]))[1], Done::Removed);
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    assert_eq!(trusted(&config, (0, 0)).as_deref(), Some(user_hash), "{config}");
    assert_eq!(trusted(&config, (1, 0)), None, "{config}");
    assert!(fs::read_to_string(&hooks_path).unwrap().contains(theirs));
}

/// Two instances keep the shared hook (dogfooding, DECISIONS 2026-12-20): the first one's opt-out leaves the entry
/// the second still keeps, the second one's then removes it; a stale record (its home gone) keeps nothing.
#[test]
fn an_opt_out_leaves_what_another_live_instance_keeps() {
    let tmp = Scratch::new("hooks-shared");
    let roots = roots(&tmp.path().join("harnesses"));
    fs::create_dir_all(&roots.claude).unwrap();
    let registry = tmp.path().join("registry");
    let (alpha, dev) = (tmp.path().join("alpha"), tmp.path().join("dev"));
    fs::create_dir_all(&alpha).unwrap();
    fs::create_dir_all(&dev).unwrap();
    for (name, home) in [("aaaaaaaa", &alpha), ("dddddddd", &dev)] {
        set_record(&registry, name, Some(&Record::new(home, &roots)));
    }
    fs::write(registry.join("junk.json"), "not json").unwrap();
    fs::write(registry.join("notes.txt"), "{}").unwrap();
    assert_eq!(records(&registry, "dddddddd", &roots), [Record::new(&alpha, &roots)]);
    assert_eq!(done(&sync(&roots, Os::Unix, true, &[]))[0], Done::Installed);

    // The dev instance opts out: the daily driver still keeps Claude's entry.
    set_record(&registry, "dddddddd", None);
    let kept = shared(&registry, "dddddddd", &roots);
    assert_eq!(kept, [Harness::Claude, Harness::Codex, Harness::Omp, Harness::Pi]);
    assert_eq!(done(&sync(&roots, Os::Unix, false, &kept))[0], Done::Shared);
    let settings = fs::read_to_string(roots.claude.join("settings.json")).unwrap();
    assert!(settings.contains("agent report-session claude"), "{settings}");

    // Then the daily driver opts out: no one keeps it any more.
    set_record(&registry, "aaaaaaaa", None);
    set_record(&registry, "aaaaaaaa", None);
    assert_eq!(shared(&registry, "aaaaaaaa", &roots), []);
    assert_eq!(done(&sync(&roots, Os::Unix, false, &[]))[0], Done::Removed);

    // A record whose instance home is gone is stale.
    set_record(&registry, "dddddddd", Some(&Record::new(&dev, &roots)));
    fs::remove_dir_all(&dev).unwrap();
    assert_eq!(shared(&registry, "aaaaaaaa", &roots), []);
}

/// AC-RESUME-31: an opt-out waits while another instance holds the records' lock to register and keep the entry,
/// then sees its record and leaves the entry. Unserialized, it found no other keeper and removed the entry the other
/// instance had just kept.
#[test]
fn an_opt_out_waits_for_a_registration_in_progress() {
    use std::sync::mpsc;
    use std::time::Duration;

    let tmp = Scratch::new("hooks-wait");
    let roots = roots(&tmp.path().join("harnesses"));
    fs::create_dir_all(&roots.claude).unwrap();
    let registry = tmp.path().join("registry");
    let (alpha, dev) = (tmp.path().join("alpha"), tmp.path().join("dev"));
    fs::create_dir_all(&alpha).unwrap();
    fs::create_dir_all(&dev).unwrap();
    let dev_on = sync_instance(&roots, Some(&registry), (&dev, "dddddddd"), Os::Unix, true);
    assert_eq!(done(&dev_on)[0], Done::Installed);

    let held = lock(&registry).unwrap();
    let (tx, rx) = mpsc::channel();
    let opt_out = std::thread::spawn({
        let (roots, registry) = (roots.clone(), registry.clone());
        move || {
            let done = sync_instance(&roots, Some(&registry), (&dev, "dddddddd"), Os::Unix, false);
            let _ = tx.send(());
            done
        }
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(50)).is_err(),
        "the opt-out waits for the lock"
    );
    set_record(&registry, "aaaaaaaa", Some(&Record::new(&alpha, &roots)));
    assert_eq!(done(&sync(&roots, Os::Unix, true, &[]))[0], Done::Kept);
    drop(held);
    assert_eq!(done(&opt_out.join().unwrap())[0], Done::Shared);
    let settings = fs::read_to_string(roots.claude.join("settings.json")).unwrap();
    assert!(settings.contains("agent report-session claude"), "{settings}");
}

/// AC-RESUME-31: one instance registering while another opts out, at the same time: whichever goes first, the
/// registered instance keeps its entry.
#[test]
fn a_concurrent_registration_and_opt_out_keep_the_entry() {
    let tmp = Scratch::new("hooks-race");
    let roots = roots(&tmp.path().join("harnesses"));
    fs::create_dir_all(&roots.claude).unwrap();
    let registry = tmp.path().join("registry");
    let (alpha, dev) = (tmp.path().join("alpha"), tmp.path().join("dev"));
    fs::create_dir_all(&alpha).unwrap();
    fs::create_dir_all(&dev).unwrap();
    for round in 0..16 {
        set_record(&registry, "aaaaaaaa", None);
        sync_instance(&roots, Some(&registry), (&dev, "dddddddd"), Os::Unix, true);
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                barrier.wait();
                sync_instance(&roots, Some(&registry), (&alpha, "aaaaaaaa"), Os::Unix, true)
            });
            scope.spawn(|| {
                barrier.wait();
                sync_instance(&roots, Some(&registry), (&dev, "dddddddd"), Os::Unix, false)
            });
        });
        let settings = fs::read_to_string(roots.claude.join("settings.json")).unwrap();
        assert!(
            settings.contains("agent report-session claude"),
            "round {round}: {settings}"
        );
    }
}

/// AC-PERSIST-30: an opt-out keeps the entry for another instance whose record a newer build wrote, and an older
/// build of that instance leaves the record as it is.
#[test]
fn a_newer_builds_record_keeps_the_hook_and_its_bytes() {
    let tmp = Scratch::new("hooks-newer");
    let roots = roots(&tmp.path().join("harnesses"));
    fs::create_dir_all(&roots.claude).unwrap();
    let registry = tmp.path().join("registry");
    let (alpha, dev) = (tmp.path().join("alpha"), tmp.path().join("dev"));
    fs::create_dir_all(&alpha).unwrap();
    fs::create_dir_all(&dev).unwrap();
    let on = sync_instance(&roots, Some(&registry), (&alpha, "aaaaaaaa"), Os::Unix, true);
    assert_eq!(done(&on)[0], Done::Installed);
    let home = serde_json::to_string(&alpha).unwrap();
    let newer = format!(r#"{{"version":2,"home":{home},"entries":{{}}}}"#);
    fs::write(registry.join("aaaaaaaa.json"), &newer).unwrap();

    let off = sync_instance(&roots, Some(&registry), (&dev, "dddddddd"), Os::Unix, false);
    assert_eq!(done(&off)[0], Done::Shared);
    let settings = fs::read_to_string(roots.claude.join("settings.json")).unwrap();
    assert!(settings.contains("agent report-session claude"), "{settings}");

    sync_instance(&roots, Some(&registry), (&alpha, "aaaaaaaa"), Os::Unix, true);
    assert_eq!(fs::read_to_string(registry.join("aaaaaaaa.json")).unwrap(), newer);
}
