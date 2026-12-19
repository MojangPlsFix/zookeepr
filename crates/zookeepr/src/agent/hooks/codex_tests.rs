use std::path::Path;

use super::*;

#[test]
fn the_hash_is_codexs() {
    // What `codex app-server` `hooks/list` (Codex 0.177.4) gave this hook as its `currentHash`.
    assert_eq!(
        hash("/opt/zk/zookeepr agent report-session codex"),
        "sha256:d8b0345bd94336e89d180d7c80e64f242bc6e3568b6654cd1fd9aa93e8ecf795"
    );
    assert_ne!(hash("a"), hash("b"));
}

#[test]
fn keys_name_the_hooks_place() {
    assert_eq!(
        key(Path::new("/h/.codex/hooks.json"), (2, 0)),
        "/h/.codex/hooks.json:session_start:2:0"
    );
}

const USER: &str = "# my config\nmodel = \"o4\"\n\n[features]\nweb = true # mine\n";

#[test]
fn trust_is_recorded_and_hooks_turned_on_keeping_the_rest() {
    let trusted = [("/h/hooks.json:session_start:0:0".to_owned(), "sha256:aa".to_owned())];
    let out = trust(USER, &trusted, &[], &[]).unwrap().unwrap();
    assert!(
        out.starts_with("# my config\nmodel = \"o4\"\n\n[features]\nweb = true # mine\nhooks = true\n"),
        "{out}"
    );
    assert!(
        out.contains("[hooks.state.\"/h/hooks.json:session_start:0:0\"]\ntrusted_hash = \"sha256:aa\""),
        "{out}"
    );
    assert_eq!(trust(&out, &trusted, &[], &[]), Ok(None), "idempotent");
    // A new place (and hash) replaces the old one.
    let moved = [("/h/hooks.json:session_start:1:0".to_owned(), "sha256:bb".to_owned())];
    let again = trust(&out, &moved, &[trusted[0].0.clone()], &[]).unwrap().unwrap();
    assert!(!again.contains(":0:0"), "{again}");
    assert!(again.contains(":1:0\"]\ntrusted_hash = \"sha256:bb\""), "{again}");
    // Untrusting removes only ours, where the hash is still ours.
    assert_eq!(
        untrust(&again, &moved, &[]).unwrap().map(|t| t.contains("sha256:bb")),
        Some(false)
    );
    let theirs = [("/h/hooks.json:session_start:1:0".to_owned(), "sha256:other".to_owned())];
    assert_eq!(untrust(&again, &theirs, &[]), Ok(None));
    assert_eq!(untrust(USER, &moved, &[]), Ok(None));
}

#[test]
fn the_users_hooks_switch_is_never_overridden() {
    let off = "[features]\nhooks = false\n";
    let out = trust(off, &[("k".to_owned(), "h".to_owned())], &[], &[])
        .unwrap()
        .unwrap();
    assert!(out.contains("hooks = false"), "{out}");
    let empty = trust("", &[], &[], &[]).unwrap().unwrap();
    assert_eq!(empty.trim(), "[features]\nhooks = true");
}

#[test]
fn a_config_without_room_for_trust_is_refused() {
    for bad in [
        "not = toml = here",
        "hooks = 1",
        "[hooks]\nstate = 3\n",
        "features = \"x\"",
    ] {
        assert_eq!(trust(bad, &[], &[], &[]), Err(Unusable), "{bad}");
    }
    assert_eq!(untrust("not = toml = here", &[], &[]), Err(Unusable));
    assert_eq!(untrust("hooks = 1", &[("k".into(), "h".into())], &[]), Ok(None));
}

#[test]
fn moved_handlers_take_their_trust_along() {
    let hooks = Path::new("/h/hooks.json");
    assert_eq!(
        moves(hooks, &[(0, 1), (1, 0), (2, 0)], &[(0, 0), (1, 0), (1, 1)]),
        [
            (key(hooks, (0, 1)), key(hooks, (0, 0))),
            (key(hooks, (2, 0)), key(hooks, (1, 1))),
        ]
    );
    let entry =
        |at: (usize, usize), hash: &str| format!("[hooks.state.\"{}\"]\ntrusted_hash = \"{hash}\"\n", key(hooks, at));
    // Ours at 0, the user's at 1 and 2 (2 untrusted), a stale entry at 3; ours goes and the rest shift down.
    let config = format!(
        "[features]\nhooks = true\n\n{}{}{}",
        entry((0, 0), "sha256:ours"),
        entry((1, 0), "sha256:one"),
        entry((3, 0), "sha256:stale"),
    );
    let shift = moves(hooks, &[(1, 0), (2, 0), (3, 0)], &[(0, 0), (1, 0), (2, 0)]);
    let ours = [(key(hooks, (0, 0)), "sha256:ours".to_owned())];
    let out = untrust(&config, &ours, &shift).unwrap().unwrap();
    assert!(out.contains(&entry((0, 0), "sha256:one")), "{out}");
    assert!(!out.contains(":1:0") && !out.contains("sha256:ours"), "{out}");
    assert!(out.contains(&entry((2, 0), "sha256:stale")), "{out}");
    // On install, our new place is trusted after the user's moved away from it.
    let back = moves(hooks, &[(0, 0)], &[(1, 0)]);
    let ours = [(key(hooks, (0, 0)), "sha256:ours".to_owned())];
    let config = entry((0, 0), "sha256:one");
    let out = trust(&config, &ours, &[], &back).unwrap().unwrap();
    assert!(
        out.contains(&entry((1, 0), "sha256:one")) && out.contains(&entry((0, 0), "sha256:ours")),
        "{out}"
    );
    assert_eq!(untrust(&config, &[], &[]), Ok(None));
}
