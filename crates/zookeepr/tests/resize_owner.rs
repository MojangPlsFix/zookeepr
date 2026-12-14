//! Resize ownership over the daemon's socket with a real PTY (M1.T10): only the active GUI attachment sets the
//! size; non-owner streams, a CLI's `owner:true`, `terminal.read` and an owner detaching never resize;
//! `SIZE_APPLIED` precedes every byte parsed at the new size, with input and output queued in both directions;
//! a newer app connection's owner supersedes the stale one. AC-PROTO-27 to AC-PROTO-29.
#![cfg(target_os = "linux")]

mod attach_client;

use attach_client::{Client, Home, Rng, daemon, screen};
use serde_json::json;
use zookeepr_proto::frame::CloseReason;

/// `stty size` in the terminal, run through stream `stream`: `"rows cols"`.
fn stty_size(client: &mut Client, stream: u32) -> String {
    let before = client.viewer(stream).live;
    client.input(stream, b"stty size\n");
    client.until("stty size", |c| {
        let viewer = c.viewer(stream);
        viewer.live > before && viewer.tail.ends_with(b"\r\n")
    });
    client.viewer(stream).last_line()
}

#[test]
fn only_owner_resizes() {
    // AC-PROTO-27.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let owner = app.attach(&id, 80, 24, true);
    app.until_painted(owner);
    assert_eq!(stty_size(&mut app, owner), "24 80");
    app.resize(owner, 4, 120, 40);
    app.until("SIZE_APPLIED 4", |c| c.viewer(owner).sizes.iter().any(|s| s.seq == 4));
    assert_eq!(stty_size(&mut app, owner), "40 120");

    let mut hidden_app = Client::connect(&home, "app");
    let hidden = hidden_app.attach(&id, 100, 30, false);
    hidden_app.until_painted(hidden);
    hidden_app.resize(hidden, 5, 100, 30);
    let mut cli = Client::connect(&home, "cli");
    let read = cli.attach(&id, 90, 20, true);
    cli.until_painted(read);
    assert_eq!(
        (cli.viewer(read).paints[0].cols, cli.viewer(read).paints[0].rows),
        (120, 40)
    );
    cli.resize(read, 6, 90, 20);
    let text = cli.ok("terminal.read", json!({"id":id,"lines":2000}));
    assert_eq!((text["cols"].clone(), text["rows"].clone()), (json!(120), json!(40)));
    hidden_app.ok("terminal.list", json!({}));
    assert_eq!(stty_size(&mut app, owner), "40 120");
    assert_eq!(
        app.viewer(owner).sizes.iter().map(|s| s.seq).collect::<Vec<_>>(),
        vec![4]
    );

    // The owner detaching leaves the last valid geometry; a zero size from an owner is ignored too.
    app.resize(owner, 7, 0, 40);
    app.detach(owner);
    assert_eq!(stty_size(&mut hidden_app, hidden), "40 120");
    assert_eq!(
        server.terminals().with_vt(&id, |vt| vt.size().unwrap()),
        Some((120, 40))
    );
    assert!(hidden_app.viewer(hidden).sizes.is_empty());
}

#[test]
fn size_applied_orders_resize() {
    // AC-PROTO-28: 50 seeded interleavings of RESIZE with input queued to the program and output held back by
    // the credit window; the mirror resizes only at the markers and equals the daemon after each round.
    let home = Home::new();
    let server = home.serve();
    let mut app = Client::connect(&home, "app");
    let id = app.shell(&home, &server, "");
    let s = app.attach(&id, 80, 24, true);
    app.until_painted(s);
    let mut rng = Rng::new(0x5eed_0028);
    let mut expected = app.viewer(s).live;
    let mut seq = 0u32;
    for round in 0..50u64 {
        app.viewer_mut(s).crediting = false;
        let steps = rng.range(2, 7);
        for _ in 0..steps {
            if rng.range(0, 2) < 2 {
                let n = rng.range(0, 400_000);
                let marker = format!("|{round}");
                app.input(
                    s,
                    format!("head -c {n} /dev/zero | tr '\\0' x; printf '%s\\n' '{marker}'\n").as_bytes(),
                );
                expected += n as usize + marker.len() + 2;
            } else {
                seq += 1;
                let (cols, rows) = (rng.range(10, 200) as u16, rng.range(3, 60) as u16);
                app.resize(s, seq, cols, rows);
            }
        }
        seq += 1;
        app.resize(s, seq, rng.range(10, 200) as u16, rng.range(3, 60) as u16);
        app.viewer_mut(s).crediting = true;
        app.credit_all(s);
        app.until_live(s, expected);
        app.until("the round's last marker", |c| {
            c.viewer(s).sizes.last().map(|m| m.seq) == Some(seq)
        });
        let mirror = screen(app.viewer(s).mirror());
        assert_eq!(
            mirror.size,
            (
                app.viewer(s).sizes.last().unwrap().cols,
                app.viewer(s).sizes.last().unwrap().rows
            )
        );
        assert_eq!(mirror, daemon(&server, &id), "round {round}");
    }
    let seqs: Vec<u32> = app.viewer(s).sizes.iter().map(|m| m.seq).collect();
    assert_eq!(seqs, (1..=seq).collect::<Vec<_>>(), "every marker, in order");
}

#[test]
fn new_owner_supersedes_stale() {
    // AC-PROTO-29.
    let home = Home::new();
    let server = home.serve();
    let mut first = Client::connect(&home, "app");
    let id = first.shell(&home, &server, "");
    let stale = first.attach(&id, 80, 24, true);
    first.until_painted(stale);
    let mut second = Client::connect(&home, "app");
    let fresh = second.attach(&id, 100, 30, true);
    second.until_painted(fresh);
    first.until("CLOSE superseded", |c| c.viewer(stale).closed.is_some());
    assert_eq!(first.viewer(stale).closed, Some(Some(CloseReason::Superseded)));
    assert_eq!(stty_size(&mut second, fresh), "30 100");
    first.resize(stale, 1, 50, 10);
    first.ok("terminal.list", json!({}));
    assert_eq!(stty_size(&mut second, fresh), "30 100");
    second.resize(fresh, 2, 120, 40);
    second.until("SIZE_APPLIED 2", |c| c.viewer(fresh).sizes.iter().any(|m| m.seq == 2));
    assert_eq!(stty_size(&mut second, fresh), "40 120");
    assert!(first.stray.is_empty(), "{:?}", first.stray);
}
