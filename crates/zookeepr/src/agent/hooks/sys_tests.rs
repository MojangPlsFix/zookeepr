use std::fs;

use super::super::super::scratch::Scratch;
use super::*;

fn roots(base: &Path) -> Roots {
    super::super::roots(Some(base), Path::new("/nowhere"), &|_| None)
}

fn done(results: &[(Harness, Done)]) -> Vec<Done> {
    results.iter().map(|(_, done)| *done).collect()
}

#[test]
fn nothing_is_made_for_a_harness_never_run() {
    let tmp = Scratch::new("hooks-absent");
    let roots = roots(tmp.path());
    assert_eq!(done(&sync(&roots, Os::Unix, true)), [Done::Absent; 4]);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    assert_eq!(done(&sync(&roots, Os::Unix, false)), [Done::Absent; 4]);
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

    assert_eq!(done(&sync(&roots, Os::Unix, true)), [Done::Installed; 4]);
    let claude = fs::read_to_string(roots.claude.join("settings.json")).unwrap();
    assert!(
        claude.contains("// mine") && claude.contains("agent report-session claude"),
        "{claude}"
    );
    let hooks = fs::read_to_string(roots.codex.join("hooks.json")).unwrap();
    assert!(hooks.contains("agent report-session codex"), "{hooks}");
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    let canonical = fs::canonicalize(&roots.codex).unwrap().join("hooks.json");
    let key = codex::key(&canonical, (0, 0));
    let hash = codex::hash(&super::super::command(Harness::Codex, Os::Unix));
    assert!(
        config.contains(&format!("[hooks.state.\"{key}\"]\ntrusted_hash = \"{hash}\"")),
        "{config}"
    );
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
    assert_eq!(done(&sync(&roots, Os::Unix, true)), [Done::Kept; 4]);
    assert_eq!(fs::read_to_string(roots.codex.join("config.toml")).unwrap(), config);

    // Off: only ours goes.
    assert_eq!(done(&sync(&roots, Os::Unix, false)), [Done::Removed; 4]);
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
    assert_eq!(done(&sync(&roots, Os::Unix, false)), [Done::Absent; 4]);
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
    let results = sync(&roots, Os::Unix, true);
    assert_eq!(done(&results), [Done::Failed, Done::Failed, Done::Absent, Done::Failed]);
    assert_eq!(fs::read_to_string(roots.claude.join("settings.json")).unwrap(), "[1]");
    assert!(!roots.codex.join("hooks.json").exists(), "no hook without its trust");
    assert_eq!(
        fs::read_to_string(roots.pi.join(ext::FILE)).unwrap(),
        "// the user's own\n"
    );
    assert_eq!(done(&sync(&roots, Os::Unix, false))[3], Done::Failed);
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
    assert_eq!(done(&sync(&roots, Os::Unix, true))[3], Done::Installed);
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
    assert_eq!(done(&sync(&roots, Os::Unix, true))[1], Done::Installed);
    let config = fs::read_to_string(roots.codex.join("config.toml")).unwrap();
    let key = codex::key(&home.join(".codex").join("hooks.json"), (0, 0));
    assert!(config.contains(&format!("[hooks.state.\"{key}\"]")), "{config}");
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
