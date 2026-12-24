//! The rows of the Linux servers.

use zookeepr_app::vm::rail::EnvState;
use zookeepr_app::vm::settings::{Act, ServerAct, ServerRow};

use super::{labels, page_with, row};

/// Servers stand below the row that adds one: what each is and does, the switch that hides it, and its removal beside
/// it; an entry the file has wrong says so there too (AC-SSH-39).
#[test]
fn servers_have_their_rows_below_the_one_that_adds_them() {
    let server = |key: &str, state| ServerRow {
        id: format!("ssh:{key}"),
        name: format!("The {key}"),
        address: format!("dev@{key}"),
        state,
    };
    let servers = [
        server("a", EnvState::Connected),
        server("b", EnvState::Starting),
        server("c", EnvState::Stopped),
        server("d", EnvState::Stopped),
    ];
    let text = "[environments]\nhidden = [\"ssh:d\", \"ssh:gone\"]\n[servers.a]\ndestination = \"dev@a\"\nport = 1\n\
                [servers.b]\ndestination = \"dev@b\"\n[servers.c]\ndestination = \"dev@c\"\n\
                [servers.d]\ndestination = \"dev@d\"\n[servers.e]\ndestination = \"-e\"\n";
    let page = page_with(text, &servers);
    let environments = page
        .sections
        .iter()
        .find(|s| s.title == "Environments")
        .expect("the category");
    let ids: Vec<&str> = environments.rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids[ids
            .iter()
            .position(|id| *id == "server.add")
            .expect("the row that adds")..],
        [
            "server.add",
            "server.add:ssh:a",
            "server.add:ssh:b",
            "server.add:ssh:c",
            "server.add:ssh:d",
            "server.add:servers.e"
        ]
    );
    let all = page.sections.iter().flat_map(|s| &s.rows);
    assert_eq!(
        all.filter(|row| row.id.starts_with("server.add:")).count(),
        5,
        "each in one place"
    );
    assert!(ids.contains(&"environments.hidden:ssh:gone"));
    assert!(!ids.contains(&"environments.hidden:ssh:d"), "it has its own row");

    let act = |id: &str, what| {
        Some(Act::Server {
            id: id.to_owned(),
            what,
        })
    };
    let a = row(&page, "server.add:ssh:a");
    assert_eq!(
        (a.title.as_str(), a.about.as_deref()),
        ("The a", Some("dev@a. Connected."))
    );
    assert_eq!(labels(a), ["Disconnect", "Edit", "Shown"]);
    assert_eq!(a.cells[0].act, act("ssh:a", ServerAct::Disconnect));
    assert_eq!(a.cells[1].act, act("ssh:a", ServerAct::Edit));
    assert_eq!(
        a.cells[2].act,
        Some(Act::Show {
            id: "ssh:a".to_owned(),
            shown: false
        })
    );
    let remove = a.reset.as_ref().expect("Remove");
    assert_eq!(
        (remove.name.as_str(), &remove.act),
        ("Remove The a", &act("ssh:a", ServerAct::Remove))
    );
    assert!(a.problem.as_deref().is_some_and(|why| why.contains("no setting port")));
    let b = row(&page, "server.add:ssh:b");
    assert_eq!(
        (b.about.as_deref(), labels(b)[0]),
        (Some("dev@b. Connecting."), "Disconnect")
    );
    let c = row(&page, "server.add:ssh:c");
    assert_eq!(
        (c.about.as_deref(), labels(c)[0]),
        (Some("dev@c. Not connected."), "Connect")
    );
    assert_eq!(c.cells[0].act, act("ssh:c", ServerAct::Connect));
    let d = row(&page, "server.add:ssh:d");
    assert_eq!(
        (d.about.as_deref(), labels(d)),
        (Some("dev@d. Hidden."), vec!["Edit", "Hidden"])
    );
    let e = row(&page, "server.add:servers.e");
    assert!(e.problem.as_deref().is_some_and(|why| why.contains("not connected")) && e.cells.is_empty());

    // A file that cannot be read can still not be written, but a server can be connected.
    let broken = page_with("[", &servers);
    let c = row(&broken, "server.add:ssh:c");
    assert_eq!(c.cells[0].act, act("ssh:c", ServerAct::Connect));
    assert!(c.cells[1].act.is_none() && c.reset.as_ref().is_some_and(|cell| cell.act.is_none()));
}
