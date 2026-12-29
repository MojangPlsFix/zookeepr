//! What the core checks before it starts.

use super::*;

#[test]
fn socket_check_refuses_any_other_socket_naming_both() {
    let given = Path::new("/h/other/core.sock");
    let own = |paths: &[&str]| Ok(paths.iter().map(PathBuf::from).collect());
    assert_eq!(
        socket_check(given, own(&["/h/run/core.sock", "/h/other/core.sock"])),
        Ok(())
    );
    let refused = socket_check(given, own(&["/h/run/core.sock"])).unwrap_err();
    assert!(
        refused.contains("/h/other/core.sock") && refused.contains("/h/run/core.sock"),
        "{refused}"
    );
    let unresolved = socket_check(given, Err(LayoutError::MissingVar("HOME"))).unwrap_err();
    assert!(
        unresolved.contains("/h/other/core.sock") && unresolved.contains("$HOME must be set"),
        "{unresolved}"
    );
}

#[test]
fn elevated_daemon_refused_unless_allowed() {
    let ok = |e: bool, a: Option<&str>| elevation_check(Ok(e), a);
    assert_eq!(ok(false, None), Ok(()));
    assert_eq!(ok(false, Some("0")), Ok(()));
    let refused = ok(true, None).unwrap_err();
    assert!(
        refused.contains("elevated") && refused.contains("ZOOKEEPR_ALLOW_ELEVATED"),
        "{refused}"
    );
    assert!(ok(true, Some("0")).is_err());
    assert!(ok(true, Some("")).is_err());
    assert!(ok(true, Some("true")).is_err());
    assert_eq!(ok(true, Some("1")), Ok(()));
    // An unreadable token is refused like an elevated one.
    assert!(
        elevation_check(Err(io::Error::other("denied")), None)
            .unwrap_err()
            .contains("denied")
    );
    assert_eq!(elevation_check(Err(io::Error::other("denied")), Some("1")), Ok(()));
}

#[test]
fn hooks_are_ignored_without_the_feature() {
    if !cfg!(feature = "test-hooks") {
        assert_eq!(hook("PATH"), None);
    }
    assert!(real_wall_ms() > 1_700_000_000_000);
}
