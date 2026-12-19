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
    let out = trust(USER, &trusted, &[]).unwrap().unwrap();
    assert!(
        out.starts_with("# my config\nmodel = \"o4\"\n\n[features]\nweb = true # mine\nhooks = true\n"),
        "{out}"
    );
    assert!(
        out.contains("[hooks.state.\"/h/hooks.json:session_start:0:0\"]\ntrusted_hash = \"sha256:aa\""),
        "{out}"
    );
    assert_eq!(trust(&out, &trusted, &[]), Ok(None), "idempotent");
    // A new place (and hash) replaces the old one.
    let moved = [("/h/hooks.json:session_start:1:0".to_owned(), "sha256:bb".to_owned())];
    let again = trust(&out, &moved, &[trusted[0].0.clone()]).unwrap().unwrap();
    assert!(!again.contains(":0:0"), "{again}");
    assert!(again.contains(":1:0\"]\ntrusted_hash = \"sha256:bb\""), "{again}");
    // Untrusting removes only ours, where the hash is still ours.
    assert_eq!(
        untrust(&again, &moved).unwrap().map(|t| t.contains("sha256:bb")),
        Some(false)
    );
    let theirs = [("/h/hooks.json:session_start:1:0".to_owned(), "sha256:other".to_owned())];
    assert_eq!(untrust(&again, &theirs), Ok(None));
    assert_eq!(untrust(USER, &moved), Ok(None));
}

#[test]
fn the_users_hooks_switch_is_never_overridden() {
    let off = "[features]\nhooks = false\n";
    let out = trust(off, &[("k".to_owned(), "h".to_owned())], &[]).unwrap().unwrap();
    assert!(out.contains("hooks = false"), "{out}");
    let empty = trust("", &[], &[]).unwrap().unwrap();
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
        assert_eq!(trust(bad, &[], &[]), Err(Unusable), "{bad}");
    }
    assert_eq!(untrust("not = toml = here", &[]), Err(Unusable));
    assert_eq!(untrust("hooks = 1", &[("k".into(), "h".into())]), Ok(None));
}
