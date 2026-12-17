//! INT-16 · Windows security (AC-SEC-09): an elevated daemon is refused unless `ZOOKEEPR_ALLOW_ELEVATED=1`.
//! The `ZOOKEEPR_TEST_ELEVATED` hook stands in for the token, so the test needs no elevated shell.
#![cfg(all(windows, feature = "test-hooks"))]

use std::time::{Duration, Instant};

use zookeepr_testkit::Instance;

fn serve(inst: &Instance, allow: &str) -> std::process::Child {
    inst.command(env!("CARGO_BIN_EXE_zookeepr"))
        .args(["core", "serve"])
        .env("ZOOKEEPR_TEST_ELEVATED", "1")
        .env("ZOOKEEPR_ALLOW_ELEVATED", allow)
        .spawn()
        .expect("spawn core serve")
}

#[test]
fn elevated_daemon_refused_unless_allowed() {
    let inst = Instance::builder().build();
    let mut refused = serve(&inst, "0");
    let status = refused.wait().expect("wait");
    assert_eq!(status.code(), Some(1));
    assert!(inst.core_log().contains("elevated"), "{}", inst.core_log());
    assert!(!inst.daemon_lock_held());

    let mut allowed = serve(&inst, "1");
    let end = Instant::now() + Duration::from_secs(15);
    while !inst.daemon_lock_held() {
        assert!(
            allowed.try_wait().expect("try_wait").is_none(),
            "the allowed daemon exited"
        );
        assert!(Instant::now() < end, "the allowed daemon never served");
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = allowed.kill();
    let _ = allowed.wait();
}
