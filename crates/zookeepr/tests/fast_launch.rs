//! The launcher without spawning, on real sockets and a real filesystem under a temp `ZOOKEEPR_HOME` (M1.D5):
//! managed callers get `sandbox_denied` with no lock, no copy and no spawn for ENOENT, ECONNREFUSED, EACCES and
//! EPERM (AC-CLI-05, AC-CORE-52), versioned copies are atomic and idempotent (AC-UPG-03), and the collector
//! removes old copies and stale leftovers only, keeping the newest two and any copy whose executable runs
//! (AC-UPG-04 on a real directory). Part of the mutation suite.
#![cfg(unix)]

#[path = "../../zookeepr-testkit/src/caps.rs"]
mod caps;
mod launch_home;

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
#[cfg(target_os = "linux")]
use std::process::Command;
use std::sync::Barrier;
use std::thread;
use std::time::{Duration, SystemTime};

use launch_home::{Home, assert_sandbox_denied, is_root, names, source_file, version_dir};
#[cfg(feature = "test-hooks")]
use zookeepr::ipc::launch;
use zookeepr::ipc::launch::copy;
use zookeepr::ipc::launch::policy::{Action, Caller, Failure, action, classify};

#[test]
fn managed_missing_socket_is_sandbox_denied() {
    // AC-CLI-05 ENOENT: ZOOKEEPR_SOCKET names a path that does not exist.
    let home = Home::new(Some("missing.sock"));
    assert_sandbox_denied(home.connect(), "ENOENT");
    home.assert_untouched();
    assert!(!home.layout.socket.exists());
}

#[test]
fn managed_stale_socket_is_sandbox_denied() {
    // AC-CLI-05 ECONNREFUSED: a stale socket file with no listener, left untouched.
    let home = Home::new(Some("core.sock"));
    drop(UnixListener::bind(&home.layout.socket).unwrap());
    let inode = fs::metadata(&home.layout.socket).unwrap();
    assert_sandbox_denied(home.connect(), "ECONNREFUSED");
    home.assert_untouched();
    let after = fs::metadata(&home.layout.socket).unwrap();
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&after),
        std::os::unix::fs::MetadataExt::ino(&inode)
    );
}

#[test]
fn managed_unreadable_socket_is_sandbox_denied() {
    // AC-CLI-05 EACCES: a live socket file with mode 000.
    if is_root() {
        return caps::skip_without("unprivileged", "root ignores the socket's mode");
    }
    let home = Home::new(Some("core.sock"));
    let _listener = UnixListener::bind(&home.layout.socket).unwrap();
    fs::set_permissions(&home.layout.socket, fs::Permissions::from_mode(0o000)).unwrap();
    assert_sandbox_denied(home.connect(), "EACCES");
    home.assert_untouched();
}

#[cfg(feature = "test-hooks")]
#[test]
fn managed_eperm_fault_is_sandbox_denied() {
    // AC-CLI-05 EPERM: the FAULT point `connect.eperm`, with a live listener behind it.
    let mut home = Home::new(Some("core.sock"));
    let _listener = UnixListener::bind(&home.layout.socket).unwrap();
    home.env.insert(launch::FAULT_HOOK, "connect.eperm");
    assert_sandbox_denied(home.connect(), "EPERM");
    home.assert_untouched();
}

#[test]
fn raw_errnos_map_to_the_sandbox_set() {
    // The kernel's EPERM (1) and EACCES (13) are both `PermissionDenied`; ENOENT (2) and ECONNREFUSED (111 on
    // Linux) are the other two members of the D43 set.
    for errno in [1, 13] {
        assert_eq!(classify(&io::Error::from_raw_os_error(errno)), Failure::Denied);
    }
    assert_eq!(classify(&io::Error::from_raw_os_error(2)), Failure::Missing);
    let home = Home::new(Some("core.sock"));
    drop(UnixListener::bind(&home.layout.socket).unwrap());
    let err = std::os::unix::net::UnixStream::connect(&home.layout.socket).unwrap_err();
    assert_eq!(classify(&err), Failure::Refused);
    assert_eq!(action(Caller::Managed, Failure::Refused), Action::SandboxDenied);
}

#[test]
fn versioned_copy_atomic_idempotent() {
    // AC-UPG-03: 8 concurrent ensures leave one complete copy and no temp dirs; a second ensure copies nothing.
    let home = Home::new(None);
    let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let source = source_file(&home.root, &bytes);
    let barrier = Barrier::new(8);
    let copies: Vec<copy::VersionedCopy> = thread::scope(|s| {
        let all: Vec<_> = (0..8)
            .map(|_| {
                s.spawn(|| {
                    barrier.wait();
                    copy::ensure(&home.layout, "0.4.0", &source).unwrap()
                })
            })
            .collect();
        all.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let dir = &copies[0].dir;
    assert!(copies.iter().all(|c| &c.dir == dir && c.bin == dir.join("zookeepr")));
    assert!(copies.iter().any(|c| c.copied));
    assert_eq!(names(&home.layout.core), [dir.file_name().unwrap().to_str().unwrap()]);
    assert_eq!(names(dir), ["zookeepr"]);
    assert_eq!(fs::read(&copies[0].bin).unwrap(), bytes);

    let mtime = fs::metadata(&copies[0].bin).unwrap().modified().unwrap();
    let again = copy::ensure(&home.layout, "0.4.0", &source).unwrap();
    assert!(!again.copied);
    assert_eq!((&again.dir, &again.key), (dir, &copies[0].key));
    assert_eq!(fs::metadata(&again.bin).unwrap().modified().unwrap(), mtime);

    // Another build gets its own directory; a truncated copy is replaced.
    let other = source_file(&home.root, b"other build");
    let second = copy::ensure(&home.layout, "0.4.0", &other).unwrap();
    assert_ne!(second.dir, *dir);
    fs::write(&second.bin, b"trunc").unwrap();
    let repaired = copy::ensure(&home.layout, "0.4.0", &other).unwrap();
    assert!(repaired.copied);
    assert_eq!(fs::read(&repaired.bin).unwrap(), b"other build");
    assert_eq!(
        names(&home.layout.core).len(),
        2,
        "no leftovers: {:?}",
        names(&home.layout.core)
    );
}

#[test]
fn versioned_copy_takes_sidecars_and_fails_cleanly() {
    // Windows sidecars (`ghostty-vt.dll`, `conpty\`) travel with the executable when present.
    let home = Home::new(None);
    let source = source_file(&home.root, b"exe");
    let install = source.parent().unwrap();
    fs::write(install.join("ghostty-vt.dll"), b"dll").unwrap();
    fs::create_dir_all(install.join("conpty/x64")).unwrap();
    fs::write(install.join("conpty/x64/OpenConsole.exe"), b"oc").unwrap();
    let copy = copy::ensure(&home.layout, "0.4.0", &source).unwrap();
    assert_eq!(names(&copy.dir), ["conpty", "ghostty-vt.dll", "zookeepr"]);
    assert_eq!(fs::read(copy.dir.join("conpty/x64/OpenConsole.exe")).unwrap(), b"oc");

    // AC-CLI-04 precondition: an unwritable core dir fails the ensure and leaves no temp dir.
    if is_root() {
        return caps::skip_without("unprivileged", "root writes into a 0500 core dir");
    }
    let other = source_file(&home.root, b"exe 2");
    fs::set_permissions(&home.layout.core, fs::Permissions::from_mode(0o500)).unwrap();
    let err = copy::ensure(&home.layout, "0.4.0", &other).unwrap_err();
    fs::set_permissions(&home.layout.core, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(names(&home.layout.core).len(), 1);
}

#[test]
fn gc_collects_old_copies_and_stale_leftovers_only() {
    // AC-UPG-04 without a running copy: of v1–v4 with v4 ensured, the newest two remain; a stale `.tmp-` goes,
    // a fresh one and foreign entries stay.
    let home = Home::new(None);
    version_dir(&home, "0.1.0-11111111", 400, b"v1");
    version_dir(&home, "0.2.0-22222222", 300, b"v2");
    version_dir(&home, "0.3.0-33333333", 200, b"v3");
    let v4 = version_dir(&home, "0.4.0-44444444", 100, b"v4");
    let stale = home.layout.core.join(".tmp-0.0.1+deadbeef-1-2-3");
    fs::create_dir_all(stale.join("inner")).unwrap();
    fs::File::open(&stale)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    fs::create_dir_all(home.layout.core.join(".tmp-fresh")).unwrap();
    fs::create_dir_all(home.layout.core.join("notes")).unwrap();
    fs::write(home.layout.core.join("README"), b"foreign").unwrap();
    let current = copy::VersionedCopy {
        key: "0.4.0+44444444".to_owned(),
        bin: v4.join("zookeepr"),
        dir: v4,
        copied: false,
    };
    let mut removed = copy::collect(&home.layout, &current).unwrap();
    removed.sort();
    assert_eq!(
        removed,
        [".tmp-0.0.1+deadbeef-1-2-3", "0.1.0-11111111", "0.2.0-22222222"]
    );
    assert_eq!(
        names(&home.layout.core),
        [".tmp-fresh", "0.3.0-33333333", "0.4.0-44444444", "README", "notes"]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn gc_keeps_newest_two_and_the_one_in_use() {
    // AC-UPG-04 on a real directory: v1 runs (a copy of `sleep`), v4 is ensured: {v4, v3, v1} remain.
    let home = Home::new(None);
    let sleep = fs::read("/bin/sleep").unwrap();
    let v1 = version_dir(&home, "0.1.0-11111111", 400, &sleep);
    version_dir(&home, "0.2.0-22222222", 300, b"v2");
    version_dir(&home, "0.3.0-33333333", 200, b"v3");
    let v4 = version_dir(&home, "0.4.0-44444444", 100, b"v4");
    fs::create_dir_all(home.layout.core.join(".tmp-0.0.1+deadbeef-1-2-3")).unwrap();
    let stale = home.layout.core.join(".tmp-0.0.1+deadbeef-1-2-3");
    fs::File::open(&stale)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    fs::write(home.layout.core.join("README"), b"foreign").unwrap();

    let mut running = Command::new(v1.join("zookeepr")).arg("5").spawn().unwrap();
    let current = copy::VersionedCopy {
        key: "0.4.0+44444444".to_owned(),
        bin: v4.join("zookeepr"),
        dir: v4,
        copied: false,
    };
    let removed = copy::collect(&home.layout, &current);
    running.kill().unwrap();
    running.wait().unwrap();
    let mut removed = removed.unwrap();
    removed.sort();
    assert_eq!(removed, [".tmp-0.0.1+deadbeef-1-2-3", "0.2.0-22222222"]);
    assert_eq!(
        names(&home.layout.core),
        ["0.1.0-11111111", "0.3.0-33333333", "0.4.0-44444444", "README"]
    );
}
