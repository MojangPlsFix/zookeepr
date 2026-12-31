use std::fs;

use super::super::super::scratch::Scratch;
use super::*;

fn roots(base: &Path) -> Roots {
    super::super::roots(Some(base), Path::new("/nowhere"), &|_| None)
}

/// One mark for each way to install a hook, whatever the table holds: a hook outlives the entry of its harness.
const SETTINGS: Mark = mark(
    "claude",
    "Claude Code",
    (Hook::SettingsJson, |roots| Some(&roots.claude)),
);
const TRUSTED: Mark = mark("codex", "Codex", (Hook::TrustedHooksJson, |roots| Some(&roots.codex)));
const EXTENSION: Mark = mark("pi", "Pi", (Hook::Extension, |roots| Some(&roots.pi)));
const OTHER: Mark = mark("omp", "omp", (Hook::Extension, |roots| roots.omp.as_deref()));
const PLUGIN: Mark = mark("opencode", "OpenCode", (Hook::TuiPlugin, |roots| Some(&roots.opencode)));

const HOOKS_FILE: Mark = mark("copilot", "Copilot", (Hook::HooksFile, |roots| Some(&roots.copilot)));

const ALL: &[Mark] = &[SETTINGS, TRUSTED, OTHER, EXTENSION, PLUGIN, HOOKS_FILE];
const CLAUDE: &[Mark] = &[SETTINGS];
const CODEX: &[Mark] = &[TRUSTED];

const fn mark(key: &'static str, name: &'static str, hook: (Hook, harness::HookDir)) -> Mark {
    Mark {
        key,
        name,
        hook: Some(hook),
        skill: zookeepr_proto::skill::SkillTarget::Agents,
    }
}

fn done(results: &[Synced]) -> Vec<Done> {
    results.iter().map(|(_, _, done)| done.clone()).collect()
}

/// A removal from the dirs of `roots`, with no other instance around.
fn remove(roots: &Roots) -> Vec<Synced> {
    remove_all(&config_dirs(roots, ALL), Os::Unix, &[], ALL)
}

/// `who`, an instance in the real home, installs the hooks of `harnesses`.
fn on(roots: &Roots, real: &RealHome, who: (&Path, &str), harnesses: &[Mark]) -> Vec<Synced> {
    install_hooks(roots, Some(real), who, Os::Unix, harnesses)
}

/// `who` opts out.
fn off(roots: &Roots, real: &RealHome, who: (&Path, &str)) -> Vec<Synced> {
    remove_hooks(roots, Some(real), who, Os::Unix, ALL)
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
fn a_harness_never_run_gets_its_folder_and_only_when_asked() {
    let tmp = Scratch::new("hooks-absent");
    let roots = roots(tmp.path());
    let part = |harness: &Mark| inspect(&roots, Os::Unix, harness).unwrap().0;
    assert!(ALL.iter().all(|harness| part(harness) == HookPart::Missing));
    assert_eq!(remove(&roots), []);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    assert_eq!(done(&install_all(&roots, Os::Unix, CLAUDE)), [Done::Installed]);
    assert_eq!(part(&SETTINGS), HookPart::Current);
    assert!(!roots.codex.exists() && !roots.pi.exists());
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

    fs::create_dir_all(&roots.opencode).unwrap();
    let theirs = "{\n  // mine\n  \"plugin\": [\"theirs\"]\n}\n";
    fs::write(roots.opencode.join(plugin::CONFIG), theirs).unwrap();

    assert_eq!(done(&install_all(&roots, Os::Unix, ALL)), vec![Done::Installed; 6]);
    let claude = fs::read_to_string(roots.claude.join("settings.json")).unwrap();
    assert!(
        claude.contains("// mine") && claude.contains("agent report-session claude"),
        "{claude}"
    );
    let hooks = fs::read_to_string(roots.codex.join("hooks.json")).unwrap();
    assert!(hooks.contains("agent report-session codex"), "{hooks}");
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    let key = codex::key(&canonical_hooks(&roots.codex), (0, 0));
    let hash = codex::hash(&super::super::command(&TRUSTED, Os::Unix));
    assert_eq!(trusted(&config, &key), Some(hash), "{config}");
    assert!(
        config.starts_with("model = \"o4\" # mine\n") && config.contains("hooks = true"),
        "{config}"
    );
    let omp = fs::read_to_string(roots.omp.as_ref().unwrap().join(ext::FILE)).unwrap();
    assert_eq!(omp, ext::text(&OTHER));
    assert_eq!(
        fs::read_to_string(roots.pi.join(ext::FILE)).unwrap(),
        ext::text(&EXTENSION)
    );
    let opencode = hook_file(Hook::TuiPlugin, &roots.opencode);
    assert_eq!(fs::read_to_string(&opencode).unwrap(), ext::text(&PLUGIN));
    let settings_of = || fs::read_to_string(roots.opencode.join(plugin::CONFIG)).unwrap();
    assert!(
        settings_of().contains("\"./plugins/zookeepr-session/tui.js\"") && settings_of().contains("\"theirs\""),
        "{}",
        settings_of()
    );

    // Idempotent.
    assert_eq!(done(&install_all(&roots, Os::Unix, ALL)), vec![Done::Kept; 6]);
    assert_eq!(fs::read_to_string(roots.codex.join("config.toml")).unwrap(), config);

    // Off: only ours goes.
    assert_eq!(done(&remove(&roots)), vec![Done::Removed; 6]);
    assert_eq!(settings_of(), theirs);
    assert!(!roots.opencode.join("plugins").exists(), "it was not there before");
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
    assert_eq!(remove(&roots), []);
}

/// The folder of hooks is the user's too: only our file goes, and the folder when it held nothing else.
#[test]
fn a_file_of_hooks_stands_beside_the_users() {
    let tmp = Scratch::new("hooks-file");
    let roots = roots(tmp.path());
    let ours = roots.copilot.join("hooks/zookeepr-session.json");
    let theirs = roots.copilot.join("hooks/mine.json");
    let only = &[HOOKS_FILE];
    let part = || inspect(&roots, Os::Unix, &HOOKS_FILE).unwrap();
    install_all(&roots, Os::Unix, only);
    assert_eq!(part(), (HookPart::Current, ours.clone()));
    let file: serde_json::Value = serde_json::from_str(&fs::read_to_string(&ours).unwrap()).unwrap();
    let handler = &file["hooks"]["SessionStart"][0];
    assert_eq!((&file["version"], &handler["type"]), (&1.into(), &"command".into()));
    for (entry, os) in [("bash", Os::Unix), ("powershell", Os::Windows)] {
        assert_eq!(handler[entry], super::super::command(&HOOKS_FILE, os), "{entry}");
    }
    assert_eq!(done(&remove(&roots)), [Done::Removed]);
    assert!(!roots.copilot.join("hooks").exists());

    fs::create_dir(roots.copilot.join("hooks")).unwrap();
    fs::write(&theirs, "{}").unwrap();
    fs::write(
        &ours,
        ext::text(&HOOKS_FILE).replace("report-session copilot ", "report-session copilot -old "),
    )
    .unwrap();
    assert_eq!(part().0, HookPart::Outdated);
    install_all(&roots, Os::Unix, only);
    assert_eq!(done(&remove(&roots)), [Done::Removed]);
    assert!(theirs.is_file() && !ours.exists());

    // One of that name that is not ours is left alone.
    fs::write(&ours, "{\"version\": 1, \"hooks\": {}}").unwrap();
    assert!(matches!(part().0, HookPart::Failed { ours: false, .. }));
    assert_eq!(remove(&roots), []);
    assert!(ours.is_file());
}

/// A plugin without its entry in the settings, or an entry without its plugin, is no hook: it is offered again, and a
/// removal takes what is there.
#[test]
fn half_a_plugin_is_completed_or_removed() {
    let tmp = Scratch::new("hooks-plugin");
    let roots = roots(tmp.path());
    let opencode = &[PLUGIN];
    let part = || inspect(&roots, Os::Unix, &PLUGIN).unwrap().0;
    let file = hook_file(Hook::TuiPlugin, &roots.opencode);
    let settings = roots.opencode.join(plugin::CONFIG);
    install_all(&roots, Os::Unix, opencode);
    assert_eq!(part(), HookPart::Current);

    fs::remove_file(&settings).unwrap();
    assert_eq!(part(), HookPart::Outdated);
    assert_eq!(done(&install_all(&roots, Os::Unix, opencode)), [Done::Installed]);
    fs::remove_file(&file).unwrap();
    assert_eq!(part(), HookPart::Missing);
    assert_eq!(done(&remove(&roots)), [Done::Removed]);
    assert!(!settings.exists(), "it held nothing else");
    assert_eq!(remove(&roots), []);

    // A file and a folder that were there stay, the folder also when it is a link to an empty one.
    let plugins = roots.opencode.join("plugins");
    let own = plugins.join("own.js");
    fs::create_dir(&plugins).unwrap();
    fs::write(&own, "mine").unwrap();
    fs::write(&settings, "{}").unwrap();
    install_all(&roots, Os::Unix, opencode);
    assert_eq!(done(&remove(&roots)), [Done::Removed]);
    assert_eq!(fs::read_to_string(&settings).unwrap(), "{}");
    assert!(own.is_file() && !file.parent().unwrap().exists());
    fs::remove_dir_all(&plugins).unwrap();
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&elsewhere, &plugins).unwrap();
    #[cfg(windows)]
    super::super::super::scratch::junction(&plugins, &elsewhere);
    install_all(&roots, Os::Unix, opencode);
    assert_eq!(done(&remove(&roots)), [Done::Removed]);
    assert!(plugins.is_dir() && fs::read_dir(&elsewhere).unwrap().next().is_none());

    // The user's own file beside ours stays, and so do settings zookeepr cannot read, with the plugin they list.
    install_all(&roots, Os::Unix, opencode);
    let beside = file.with_file_name("notes.md");
    fs::write(&beside, "mine").unwrap();
    assert_eq!(done(&remove(&roots)), [Done::Removed]);
    assert!(beside.is_file() && !file.exists());
    install_all(&roots, Os::Unix, opencode);
    fs::write(&settings, "{\"plugin\": [").unwrap();
    assert!(matches!(part(), HookPart::Failed { ours: true, .. }));
    assert!(matches!(done(&remove(&roots))[..], [Done::Failed(_)]));
    assert!(file.is_file());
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
    let results = install_all(&roots, Os::Unix, &[SETTINGS, TRUSTED, EXTENSION]);
    let failed = [
        "settings.json is not a JSON object",
        "config.toml cannot be read as Codex's settings",
        "zookeepr-session.ts there is not zookeepr's",
    ]
    .map(|why| Done::Failed(why.to_owned()));
    assert_eq!(done(&results), failed);
    assert_eq!(fs::read_to_string(roots.claude.join("settings.json")).unwrap(), "[1]");
    assert!(!roots.codex.join("hooks.json").exists(), "no hook without its trust");
    assert_eq!(
        fs::read_to_string(roots.pi.join(ext::FILE)).unwrap(),
        "// the user's own\n"
    );
    // Nothing of ours in any of them: a removal has nothing to do, and fails at nothing.
    assert_eq!(remove(&roots), []);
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
    let pi = &[EXTENSION];
    assert_eq!(inspect(&roots, Os::Unix, &EXTENSION).unwrap().0, HookPart::Outdated);
    assert_eq!(done(&install_all(&roots, Os::Unix, pi)), [Done::Installed]);
    assert_eq!(
        fs::read_to_string(roots.pi.join(ext::FILE)).unwrap(),
        ext::text(&EXTENSION)
    );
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
    assert_eq!(done(&install_all(&roots, Os::Unix, CODEX)), [Done::Installed]);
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

    let both = &[SETTINGS, TRUSTED];
    assert_eq!(done(&install_all(&roots, Os::Unix, both)), vec![Done::Installed; 2]);
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert!(fs::read_to_string(&real).unwrap().contains("report-session"));
    assert_eq!((mode(&real), mode(&config)), (0o600, 0o640));
    assert_eq!(mode(&roots.codex.join("hooks.json")), 0o600, "a new file is private");
    assert_eq!(done(&remove(&roots)), vec![Done::Removed; 2]);
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(&real).unwrap(), "{}\n");
    assert_eq!(mode(&real), 0o600);
    let names: Vec<_> = fs::read_dir(&dotfiles)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["settings.json"], "no temp file left");
    fs::remove_file(&real).unwrap();
    let failed = done(&install_all(&roots, Os::Unix, CLAUDE));
    assert!(
        matches!(&failed[..], [Done::Failed(_)]),
        "a link to nothing: {failed:?}"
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

    assert_eq!(done(&install_all(&roots, Os::Unix, CODEX)), [Done::Installed]);
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    let ours = codex::hash(&super::super::command(&TRUSTED, Os::Unix));
    assert_eq!(trusted(&config, (0, 0)), Some(ours), "{config}");
    assert_eq!(trusted(&config, (1, 0)).as_deref(), Some(user_hash), "{config}");

    assert_eq!(done(&remove(&roots)), [Done::Removed]);
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    assert_eq!(trusted(&config, (0, 0)).as_deref(), Some(user_hash), "{config}");
    assert_eq!(trusted(&config, (1, 0)), None, "{config}");
    assert!(fs::read_to_string(&hooks_path).unwrap().contains(theirs));
}

/// The shared registry of a test, with the harness dirs of `home` as the defaults.
fn real(registry: &Path) -> RealHome {
    let home = registry.parent().unwrap().join("harnesses");
    RealHome {
        registry: registry.to_path_buf(),
        defaults: roots(&home),
    }
}

/// Two instances keep the shared hook (dogfooding, DECISIONS 2026-12-20): the first one's opt-out leaves the entry
/// the second still keeps and says where, and takes its own from the folder only it used; the second one's then
/// removes it; a stale record (its home gone) keeps nothing.
#[test]
fn an_opt_out_leaves_what_another_live_instance_keeps() {
    let tmp = Scratch::new("hooks-shared");
    let shared = roots(&tmp.path().join("harnesses"));
    let own = roots(&tmp.path().join("own"));
    fs::create_dir_all(&shared.claude).unwrap();
    fs::create_dir_all(&own.claude).unwrap();
    let registry = tmp.path().join("registry");
    let real = real(&registry);
    let (alpha, dev) = (tmp.path().join("alpha"), tmp.path().join("dev"));
    fs::create_dir_all(&alpha).unwrap();
    fs::create_dir_all(&dev).unwrap();
    let alpha = (alpha.as_path(), "aaaaaaaa");
    let dev = (dev.as_path(), "dddddddd");
    on(&shared, &real, alpha, CLAUDE);
    on(&own, &real, dev, CLAUDE);
    on(&shared, &real, dev, CLAUDE);
    fs::write(registry.join("junk.json"), "not json").unwrap();
    fs::write(registry.join("notes.txt"), "{}").unwrap();

    // The dev instance opts out: the daily driver still keeps the shared folder's entry.
    let gone = off(&shared, &real, dev);
    assert_eq!(
        gone,
        [
            (SETTINGS, shared.claude.clone(), Done::Shared),
            (SETTINGS, own.claude, Done::Removed),
        ]
    );
    let settings = fs::read_to_string(shared.claude.join("settings.json")).unwrap();
    assert!(settings.contains("agent report-session claude"), "{settings}");

    // Then the daily driver opts out: no one keeps it any more.
    let gone = off(&shared, &real, alpha);
    assert_eq!(gone, [(SETTINGS, shared.claude.clone(), Done::Removed)]);
    assert!(records(&registry, "none", &[]).is_empty());

    // A record whose instance home is gone is stale.
    on(&shared, &real, dev, CLAUDE);
    fs::remove_dir_all(dev.0).unwrap();
    let gone = off(&shared, &real, alpha);
    assert_eq!(done(&gone), [Done::Removed]);
}

/// AC-RESUME-36: a removal told of another `CODEX_HOME` (a terminal that sets its own, as Orca does) finds every
/// folder the instance put the hook into, an earlier start's included, and names each.
#[test]
fn a_removal_finds_the_hooks_of_an_earlier_codex_home() {
    let tmp = Scratch::new("hooks-codex-home");
    let home = tmp.path().join("home");
    let at = |codex: &str| {
        let var = tmp.path().join(codex).to_string_lossy().into_owned();
        super::super::roots(None, &home, &move |name| (name == "CODEX_HOME").then(|| var.clone()))
    };
    let (first, second, terminal) = (at("first"), at("second"), at("terminal"));
    for roots in [&first, &second, &terminal] {
        fs::create_dir_all(&roots.codex).unwrap();
    }
    let real = RealHome {
        registry: tmp.path().join("registry"),
        defaults: super::super::roots(None, &home, &|_| None),
    };
    let me = (tmp.path(), "aaaaaaaa");
    on(&first, &real, me, CODEX);
    on(&second, &real, me, CODEX);

    let gone = off(&terminal, &real, me);
    assert_eq!(
        gone,
        [
            (TRUSTED, second.codex.clone(), Done::Removed),
            (TRUSTED, first.codex.clone(), Done::Removed),
        ]
    );
    for roots in [&first, &second] {
        let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
        assert!(!config.contains("trusted_hash"), "{config}");
    }
    assert!(records(&real.registry, "none", &[]).is_empty());
    // A later start drops a folder whose hook is gone: only the current one is on record.
    on(&terminal, &real, me, CODEX);
    let kept = records(&real.registry, "none", &[]);
    assert_eq!(kept[0].dirs, config_dirs(&terminal, CODEX));
}

/// One Codex home by two names, `~/.codex` and the `CODEX_HOME` it links to: its hook goes once, and the trust recorded
/// under either name with it.
#[cfg(unix)]
#[test]
fn a_folder_with_two_names_is_cleaned_once() {
    let tmp = Scratch::new("hooks-two-names");
    let (home, target) = (tmp.path().join("home"), tmp.path().join("dotfiles"));
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(&target, home.join(".codex")).unwrap();
    let default = super::super::roots(None, &home, &|_| None);
    let var = target.to_string_lossy().into_owned();
    let named = super::super::roots(None, &home, &|name| (name == "CODEX_HOME").then(|| var.clone()));
    let real = RealHome {
        registry: tmp.path().join("registry"),
        defaults: default.clone(),
    };
    let me = (tmp.path(), "aaaaaaaa");
    on(&default, &real, me, CODEX);
    on(&named, &real, me, CODEX);
    let config = || fs::read_to_string(target.join("config.toml")).unwrap();
    assert_eq!(config().matches("trusted_hash").count(), 2, "{}", config());
    assert_eq!(off(&named, &real, me), [(TRUSTED, named.codex.clone(), Done::Removed)]);
    assert!(!config().contains("trusted_hash"), "{}", config());
}

/// AC-RESUME-36: without a record (an install from alpha 2) the harnesses' default folders are covered, whatever
/// the removing terminal names; a `~/.codex` trust written by the path as written goes too.
#[test]
fn a_removal_without_a_record_covers_the_default_folders() {
    let tmp = Scratch::new("hooks-no-record");
    let defaults = roots(&tmp.path().join("harnesses"));
    for dir in [&defaults.claude, &defaults.codex] {
        fs::create_dir_all(dir).unwrap();
    }
    for dir in [defaults.omp.as_ref().unwrap(), &defaults.pi] {
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
    }
    install_all(&defaults, Os::Unix, ALL);
    let elsewhere = roots(&tmp.path().join("orca"));
    let real = RealHome {
        registry: tmp.path().join("registry"),
        defaults: roots(&tmp.path().join("harnesses")),
    };
    let gone = off(&elsewhere, &real, (tmp.path(), "aaaaaaaa"));
    let expected: Vec<Synced> = owners::dirs(&defaults, ALL)
        .into_iter()
        .map(|(harness, dir)| (harness, dir, Done::Removed))
        .collect();
    assert_eq!(gone, expected);
    assert!(records(&real.registry, "none", &[]).is_empty());
    // An isolated instance looks only into its own.
    install_all(&defaults, Os::Unix, ALL);
    let gone = remove_hooks(&elsewhere, None, (tmp.path(), "aaaaaaaa"), Os::Unix, ALL);
    assert_eq!(gone, []);
}

/// AC-RESUME-36: a read-only file is left as it is and reported; its folder stays on record, so a later removal,
/// told of another folder, still finds it. A read-only `config.toml` keeps Codex's `hooks.json` as it is too.
#[test]
fn a_read_only_file_is_left_and_found_again() {
    let tmp = Scratch::new("hooks-read-only");
    let mine = roots(&tmp.path().join("mine"));
    let other = roots(&tmp.path().join("other"));
    fs::create_dir_all(&mine.claude).unwrap();
    fs::create_dir_all(&mine.codex).unwrap();
    let real = RealHome {
        registry: tmp.path().join("registry"),
        defaults: roots(&tmp.path().join("harnesses")),
    };
    let me = (tmp.path(), "aaaaaaaa");
    on(&mine, &real, me, &[SETTINGS, TRUSTED]);
    let files = [
        mine.claude.join("settings.json"),
        mine.codex.join("config.toml"),
        mine.codex.join("hooks.json"),
    ];
    let read = || files.each_ref().map(|path| fs::read_to_string(path).unwrap());
    let installed = read();
    let set_read_only = |read_only: bool| {
        for path in &files[..2] {
            let mut permissions = fs::metadata(path).unwrap().permissions();
            permissions.set_readonly(read_only);
            fs::set_permissions(path, permissions).unwrap();
        }
    };

    set_read_only(true);
    let gone = off(&mine, &real, me);
    let failed = ["settings.json is read-only", "config.toml is read-only"].map(|why| Done::Failed(why.to_owned()));
    assert_eq!(done(&gone), failed);
    assert_eq!(read(), installed);

    set_read_only(false);
    let gone = off(&other, &real, me);
    assert_eq!(
        gone,
        [
            (SETTINGS, mine.claude, Done::Removed),
            (TRUSTED, mine.codex, Done::Removed),
        ]
    );
    assert!(records(&real.registry, "none", &[]).is_empty());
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
    let dev_on = on(&roots, &real(&registry), (&dev, "dddddddd"), CLAUDE);
    assert_eq!(done(&dev_on)[0], Done::Installed);

    let held = lock(&registry).unwrap();
    let (tx, rx) = mpsc::channel();
    let opt_out = std::thread::spawn({
        let (roots, registry) = (roots.clone(), registry.clone());
        move || {
            let done = off(&roots, &real(&registry), (&dev, "dddddddd"));
            let _ = tx.send(());
            done
        }
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(50)).is_err(),
        "the opt-out waits for the lock"
    );
    set_record(
        &registry,
        "aaaaaaaa",
        Some(&Record::new(&alpha, config_dirs(&roots, CLAUDE))),
    );
    assert_eq!(done(&install_all(&roots, Os::Unix, CLAUDE))[0], Done::Kept);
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
        on(&roots, &real(&registry), (&dev, "dddddddd"), CLAUDE);
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                barrier.wait();
                on(&roots, &real(&registry), (&alpha, "aaaaaaaa"), CLAUDE)
            });
            scope.spawn(|| {
                barrier.wait();
                off(&roots, &real(&registry), (&dev, "dddddddd"))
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
    let made = on(&roots, &real(&registry), (&alpha, "aaaaaaaa"), CLAUDE);
    assert_eq!(done(&made)[0], Done::Installed);
    let home = serde_json::to_string(&alpha).unwrap();
    let newer = format!(r#"{{"version":2,"home":{home},"entries":{{}}}}"#);
    fs::write(registry.join("aaaaaaaa.json"), &newer).unwrap();

    let gone = off(&roots, &real(&registry), (&dev, "dddddddd"));
    assert_eq!(done(&gone)[0], Done::Shared);
    let settings = fs::read_to_string(roots.claude.join("settings.json")).unwrap();
    assert!(settings.contains("agent report-session claude"), "{settings}");

    on(&roots, &real(&registry), (&alpha, "aaaaaaaa"), CLAUDE);
    assert_eq!(fs::read_to_string(registry.join("aaaaaaaa.json")).unwrap(), newer);
}
