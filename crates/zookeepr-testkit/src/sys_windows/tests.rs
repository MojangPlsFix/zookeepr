use super::*;
use std::io::{Read, Write};

#[test]
fn own_process_identity_and_command_line() {
    let me = std::process::id();
    let start = start_time(me).unwrap();
    assert!(alive(me, start));
    assert!(!alive(me, start + 1));
    assert!(
        !terminate(me, start + 1),
        "a different creation time is never terminated"
    );
    assert_eq!(image_path(me).unwrap(), std::env::current_exe().unwrap());
    let line = command_line(me).unwrap();
    assert!(line.contains("zookeepr_testkit"), "{line}");
    assert!(processes().iter().any(|&(pid, _)| pid == me));
}

#[test]
fn a_child_is_seen_terminated_and_gone() {
    let mut child = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "pause"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let start = start_time(pid).unwrap();
    assert!(processes().contains(&(pid, std::process::id())));
    assert!(terminate(pid, start));
    child.wait().unwrap();
    assert!(!alive(pid, start));
    assert!(!terminate(pid, start));
}

#[test]
fn a_working_directory_holder_is_named() {
    let dir = std::env::temp_dir().join(format!("zk-sys-cwd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut child = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "pause"])
        .current_dir(&dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // `CreateProcess` returns before the child's loader opens its working directory; `pause` prompts only
    // after, so its first output byte says the directory is held.
    let mut prompt = child.stdout.take().unwrap();
    assert_ne!(prompt.read(&mut [0; 64]).unwrap(), 0, "cmd.exe exited before pausing");
    let holders = pids_using(&dir).unwrap();
    let refused = std::fs::remove_dir(&dir).unwrap_err().raw_os_error();
    drop(child.stdin.take());
    child.wait().unwrap();
    assert_eq!((holders, refused), (vec![child.id()], Some(32)));
    assert_eq!(pids_using(&dir).unwrap(), Vec::<u32>::new());
    std::fs::remove_dir(&dir).unwrap();
}

#[test]
fn pipe_instances_release_readers() {
    let name = format!(r"\\.\pipe\zk-sys-test-{}", std::process::id());
    let mut server = pipe_instance(&name).unwrap();
    let reader_name = name;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        File::open(reader_name).unwrap().read_to_string(&mut text).unwrap();
        text
    });
    pipe_accept(&server).unwrap();
    server.write_all(b"go").unwrap();
    drop(server);
    assert_eq!(reader.join().unwrap(), "go");
}

#[test]
fn process_counters_name_this_process_and_its_memory() {
    let me = std::process::id();
    let all = process_counters();
    let mine = all.iter().find(|p| p.pid == me).expect("this process in the snapshot");
    let exe = std::env::current_exe().unwrap();
    assert_eq!(mine.name, exe.file_name().unwrap().to_string_lossy());
    assert_eq!(Some(mine.ppid), parent_pid());
    // A 64 MiB touched heap block shows up in private commit (the offsets read the right fields).
    let before = mine.private_bytes;
    let block = std::hint::black_box(vec![1u8; 64 << 20]);
    let after = process_counters().into_iter().find(|p| p.pid == me).unwrap();
    assert!(
        after.private_bytes >= before + (60 << 20),
        "{before} → {}",
        after.private_bytes
    );
    assert!(after.working_set >= 64 << 20 && after.switches > 0, "{after:?}");
    // Windows counts processor time by its clock's ticks: a short process may have none yet.
    crate::wait_for("processor time", crate::PATIENCE, || {
        std::hint::black_box((0..1_000_000u64).fold(0, u64::wrapping_add));
        let mine = process_counters().into_iter().find(|p| p.pid == me)?;
        (mine.cpu_100ns > 0).then_some(())
    });
    drop(block);
}

/// A thread this test starts is found by id in the snapshot, and its start address resolves to this test
/// binary; the per-thread counts sum to the process total.
#[test]
fn threads_are_counted_and_attributed_to_their_start_module() {
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let worker = std::thread::spawn(move || {
        // SAFETY: no arguments; returns this thread's id.
        tx.send(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() })
            .unwrap();
        let _ = stop_rx.recv();
    });
    let tid = rx.recv().unwrap();
    let me = std::process::id();
    let mine = process_counters().into_iter().find(|p| p.pid == me).unwrap();
    assert!(
        mine.threads.iter().any(|t| t.0 == tid),
        "{tid} not in {:?}",
        mine.threads
    );
    assert_eq!(mine.threads.iter().map(|t| t.1).sum::<u64>(), mine.switches);
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_string_lossy().to_lowercase();
    // Rust threads start in the std thread trampoline, which is linked into this binary.
    assert_eq!(thread_start_modules(me, &[tid]), [Some(name)]);
    stop_tx.send(()).unwrap();
    worker.join().unwrap();
}

#[test]
fn a_bare_inbox_conpty_is_drained_to_eof() {
    let (took, drained) = conpty_drain(None, "cmd.exe /d /c echo zk-bare-conpty", 80, 25, || {}).unwrap();
    assert!(drained >= "zk-bare-conpty".len() as u64, "{drained} bytes");
    assert!(took < Duration::from_secs(20), "{took:?}");
}

#[test]
fn socket_files_are_told_apart() {
    let dir = std::env::temp_dir().join(format!("zk-sock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("file"), "x").unwrap();
    drop(uds_windows::UnixListener::bind(dir.join("s.sock")).unwrap());
    assert_eq!(is_socket(&dir.join("s.sock")), Some(true), "a stale socket file");
    assert_eq!(is_socket(&dir.join("file")), Some(false));
    assert_eq!(is_socket(&dir), Some(false));
    assert_eq!(is_socket(&dir.join("nothing")), None);
    std::fs::remove_dir_all(&dir).unwrap();
}
