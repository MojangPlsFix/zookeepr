//! The SSH test bed (testing/E2E.md §2.15): `Sshd` with the system's `ssh`, and `Relay` alone and between the two.
#![cfg(target_os = "linux")]

use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use zookeepr_testkit::sshd::HOST;
use zookeepr_testkit::{Must as _, PATIENCE, Relay, Sshd, eventually, skip_without, wait_for};

/// A server, or this test ends here.
macro_rules! sshd {
    () => {
        match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        }
    };
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_owned()
}

#[test]
fn a_login_has_the_servers_home_and_shell_and_a_clean_stream() {
    let mut sshd = sshd!();
    sshd.env("ZK_MARK", "it's set");
    let out = sshd.run("printf '%s\\n' \"$HOME\" \"$PWD\" \"$SHELL\" \"$ZK_MARK\"; test -n \"$SSH_CONNECTION\"");
    assert!(out.status.success(), "{}\n{}", text(&out.stderr), sshd.log());
    let home = sshd.home().display().to_string();
    assert_eq!(text(&out.stdout), format!("{home}\n{home}\n/bin/bash\nit's set"));

    // Bytes pass unchanged, both ways.
    let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(200_000).collect();
    let mut ssh = sshd.ssh();
    let cat = ssh
        .args(["-T", "--", HOST, "cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut cat = cat.spawn().must("start ssh");
    let (mut stdin, sent) = (cat.stdin.take().must("stdin"), bytes.clone());
    let writer = std::thread::spawn(move || stdin.write_all(&sent).must("send"));
    let mut back = Vec::new();
    cat.stdout.take().must("stdout").read_to_end(&mut back).must("read");
    writer.join().must("the writer");
    assert!(back == bytes, "{} bytes came back", back.len());
    assert!(cat.wait().must("wait").success());

    // What the shell prints before the command, once, as a user's `.bashrc` may.
    fs::write(sshd.home().join(".bashrc"), "echo hello from bashrc\n").must("write .bashrc");
    assert_eq!(text(&sshd.run("echo done").stdout), "hello from bashrc\ndone");
    sshd.shell("/bin/sh");
    assert_eq!(text(&sshd.run("echo $SHELL").stdout), "/bin/sh");
}

#[test]
fn every_way_a_sign_in_fails() {
    let sshd = sshd!();
    let refused = |why: &str| {
        let out = sshd.run("true");
        assert!(!out.status.success(), "{why}: signed in");
        assert!(text(&out.stderr).contains(why), "{why}: {}", text(&out.stderr));
    };
    let known = fs::read(sshd.known_hosts()).must("known_hosts");
    let before = sshd.fingerprint();
    sshd.forget_host();
    refused("Host key verification failed");
    fs::write(sshd.known_hosts(), known).must("restore known_hosts");
    assert!(sshd.run("true").status.success());
    sshd.change_host_key();
    refused("REMOTE HOST IDENTIFICATION HAS CHANGED");
    assert_ne!(sshd.fingerprint(), before);
    // Asked, `ssh` shows this fingerprint and takes it for an answer.
    sshd.forget_host();
    let answer = sshd.client_dir().join("askpass");
    let script = format!("#!/bin/sh\necho \"$1\" >&2\necho '{}'\n", sshd.fingerprint());
    fs::write(&answer, script).must("write the answer");
    fs::set_permissions(&answer, fs::Permissions::from_mode(0o755)).must("chmod");
    let mut ssh = sshd.ssh();
    ssh.env("SSH_ASKPASS", &answer).env("SSH_ASKPASS_REQUIRE", "force");
    let out = ssh
        .args(["-T", "--", HOST, "true"])
        .stdin(Stdio::null())
        .output()
        .must("ssh");
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains(&sshd.fingerprint()), "{}", text(&out.stderr));
    sshd.lock_key("a secret");
    refused("Permission denied");
    fs::write(&answer, "#!/bin/sh\necho 'a secret'\n").must("write the answer");
    let mut ssh = sshd.ssh();
    ssh.env("SSH_ASKPASS", &answer).env("SSH_ASKPASS_REQUIRE", "force");
    let out = ssh
        .args(["-T", "--", HOST, "true"])
        .stdin(Stdio::null())
        .output()
        .must("ssh");
    assert!(out.status.success(), "{}", text(&out.stderr));
    sshd.refuse_key();
    refused("Permission denied");
}

#[test]
fn a_server_that_goes_away_and_comes_back() {
    let mut sshd = sshd!();
    let start = "setsid sleep 1000 </dev/null >/dev/null 2>&1 & echo $!";
    let left = text(&sshd.run(start).stdout);
    let alive = |sshd: &Sshd| {
        text(
            &sshd
                .run(&format!("kill -0 {left} 2>/dev/null && echo alive || echo gone"))
                .stdout,
        )
    };
    assert_eq!(alive(&sshd), "alive", "a login's `setsid` process outlives it");
    let (mut cat, mut lines) = typing(&sshd);
    sshd.kill_connections();
    assert_eq!(lines.read_line(&mut String::new()).must("read"), 0);
    assert_eq!(cat.wait().must("wait").code(), Some(255));
    assert_eq!(alive(&sshd), "alive");
    sshd.power_off();
    let out = sshd.run("true");
    assert!(
        text(&out.stderr).contains("Connection refused"),
        "{}",
        text(&out.stderr)
    );
    sshd.power_on();
    assert_eq!(alive(&sshd), "gone");
}

/// `cat` on the server into the file `got`, over one connection.
fn typing(sshd: &Sshd) -> (Child, BufReader<std::process::ChildStdout>) {
    let mut ssh = sshd.ssh();
    let mut cat = ssh.args(["-T", "--", HOST, "echo ready; exec cat >got"]);
    cat = cat.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut cat = cat.spawn().must("start ssh");
    let mut lines = BufReader::new(cat.stdout.take().must("stdout"));
    let mut line = String::new();
    lines.read_line(&mut line).must("read");
    assert_eq!(line, "ready\n");
    (cat, lines)
}

#[test]
fn what_was_typed_into_a_cut_connection_arrives_when_it_heals() {
    let mut sshd = sshd!();
    let relay = Relay::to(sshd.addr());
    sshd.via(relay.addr());
    let (mut cat, _lines) = typing(&sshd);
    let got = sshd.home().join("got");
    relay.cut_open();
    writeln!(cat.stdin.as_mut().must("stdin"), "late").must("type");
    // Another connection passes, and the bytes are still under way after its whole sign-in.
    assert_eq!(text(&sshd.run("cat got").stdout), "");
    // The program that sent them is gone, as an app that gave up is.
    cat.kill().must("kill ssh");
    cat.wait().must("wait");
    eventually("the other connection to end", PATIENCE, || relay.open() == 1);
    relay.heal();
    eventually("the late line to arrive", PATIENCE, || {
        fs::read_to_string(&got).is_ok_and(|text| text == "late\n")
    });
    eventually("the old connection to end", PATIENCE, || relay.open() == 0);

    // A cut of everything: nobody gets in, and `ssh` is not told.
    relay.cut();
    let mut ssh = sshd.ssh();
    let out = ssh
        .args(["-o", "ConnectTimeout=1", "--", HOST, "true"])
        .output()
        .must("ssh");
    assert!(text(&out.stderr).contains("timed out"), "{}", text(&out.stderr));
}

/// A client and the server's side of one connection through `relay`.
fn pair(relay: &Relay, target: &TcpListener) -> (TcpStream, TcpStream) {
    let client = TcpStream::connect(relay.addr()).must("connect");
    client.set_read_timeout(Some(PATIENCE)).must("a deadline");
    let server = target.accept().must("accept").0;
    server.set_read_timeout(Some(PATIENCE)).must("a deadline");
    (client, server)
}

#[test]
fn delay_and_rate_hold_each_way() {
    let target = TcpListener::bind("127.0.0.1:0").must("bind");
    let relay = Relay::to(target.local_addr().must("addr"));
    let (mut client, mut server) = pair(&relay, &target);
    let mut byte = [0];

    relay.delay(Duration::from_millis(40));
    let sent = Instant::now();
    client.write_all(b"?").must("send");
    server.read_exact(&mut byte).must("receive");
    let there = sent.elapsed();
    server.write_all(b"!").must("answer");
    client.read_exact(&mut byte).must("receive");
    assert!(there >= Duration::from_millis(40), "{there:?}");
    assert!(sent.elapsed() >= Duration::from_millis(80), "{:?}", sent.elapsed());

    // 100 kB at 500 kB/s take 200 ms, and the other way stays free.
    relay.delay(Duration::ZERO);
    relay.rate(Some(500_000));
    let sent = Instant::now();
    let flood = std::thread::spawn({
        let mut server = server.try_clone().must("clone");
        move || server.write_all(&[b'x'; 100_000]).must("flood")
    });
    client.write_all(b"?").must("send");
    server.read_exact(&mut byte).must("receive");
    let mut back = vec![0; 100_000];
    client.read_exact(&mut back).must("receive");
    assert!(sent.elapsed() >= Duration::from_millis(200), "{:?}", sent.elapsed());
    flood.join().must("the flood");

    // One side's end reaches the other after the bytes before it; the other way stays open.
    relay.rate(None);
    client.write_all(b"last").must("send");
    client.shutdown(std::net::Shutdown::Write).must("end");
    let mut rest = String::new();
    server.read_to_string(&mut rest).must("receive");
    assert_eq!(rest, "last");
    server.write_all(b"!").must("answer");
    client.read_exact(&mut byte).must("receive");
    drop(server);
    assert_eq!(client.read(&mut byte).must("the end"), 0);
    wait_for("the connection to be forgotten", PATIENCE, || {
        (relay.open() == 0).then_some(())
    });

    let (mut client, mut server) = pair(&relay, &target);
    relay.close_all();
    assert_eq!(client.read(&mut byte).must("the end"), 0);
    assert_eq!(server.read(&mut byte).must("the end"), 0);
}

#[test]
fn no_program_of_a_test_reaches_the_users_ssh() {
    let sshd = sshd!();
    let out = sshd.ssh().args(["-G", "--", HOST]).output().must("ssh -G");
    let settings = text(&out.stdout);
    let root = sshd.client_dir().display().to_string();
    for key in ["identityfile", "userknownhostsfile"] {
        let of_key: Vec<&str> = settings.lines().filter(|l| l.starts_with(key)).collect();
        assert!(
            !of_key.is_empty() && of_key.iter().all(|l| l.contains(&root)),
            "{of_key:?}"
        );
    }
    assert!(settings.lines().any(|l| l == "identityagent none"), "{settings}");
}
