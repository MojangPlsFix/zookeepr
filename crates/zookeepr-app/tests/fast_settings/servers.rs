//! The rows of the Linux servers.

use zookeepr_app::vm::rail::EnvState;
use zookeepr_app::vm::server_state::{Act as Step, ServerBanner};
use zookeepr_app::vm::settings::shown::Shown;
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
        installing: None,
        banner: None,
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
        (Some("dev@b. Connecting to The b…"), "Cancel")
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

/// AC-SSH-91: how far a connection is and why there is none stand in the row, with the next step first.
#[test]
fn a_servers_row_says_how_its_connection_goes() {
    let text = "[servers.a]\ndestination = \"dev@a\"\n";
    let page = |state, installing, banner: Option<(&str, &[(&'static str, Step)])>| {
        let server = ServerRow {
            id: "ssh:a".to_owned(),
            name: "Bee".to_owned(),
            address: "dev@a".to_owned(),
            state,
            installing,
            banner: banner.map(|(text, actions)| ServerBanner {
                key: "server_any",
                sign: None,
                text: text.to_owned(),
                actions: actions.to_vec(),
            }),
        };
        page_with(text, &[server])
    };
    let told = |page: &super::Page| {
        let row = row(page, "server.add:ssh:a");
        let cells = row.cells.iter().map(|cell| (cell.label.clone(), cell.id.clone()));
        let cells: Vec<_> = cells.filter(|(_, id)| id.starts_with("settings.server.")).collect();
        (row.about.clone().unwrap_or_default(), row.failed.clone(), cells)
    };
    let buttons = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        let id = |key: &str| format!("settings.server.{key}:ssh:a");
        list.iter().map(|(label, key)| ((*label).to_owned(), id(key))).collect()
    };
    let edit = ("Edit", "edit");
    assert_eq!(
        told(&page(EnvState::Starting, Some(40), None)),
        (
            "dev@a. Setting up Bee, 40%…".to_owned(),
            None,
            buttons(&[("Cancel", "disconnect"), edit])
        )
    );
    let why = "Bee did not accept the sign-in.";
    let failed = page(EnvState::Stopped, None, Some((why, &[("Try again", Step::Connect)])));
    assert_eq!(
        told(&failed),
        (
            "dev@a".to_owned(),
            Some(why.to_owned()),
            buttons(&[("Try again", "connect"), edit])
        )
    );
    assert_eq!(row(&failed, "server.add:ssh:a").problem, None, "the file is right");
    // zookeepr keeps trying, which can be ended.
    let away = page(EnvState::Away, None, Some((why, &[("Try now", Step::Connect)])));
    let both = [("Try now", "connect"), ("Disconnect", "disconnect"), edit];
    assert_eq!(told(&away).2, buttons(&both));
    let changed = [("Show details", Step::Details), ("Try again", Step::Connect)];
    let changed = page(EnvState::Stopped, None, Some((why, &changed)));
    let both = [("Show details", "details"), ("Try again", "connect"), edit];
    assert_eq!(told(&changed).2, buttons(&both));
    // Another entry for the core of `wsl:Arch`; the row has its own `Remove`.
    let same = [
        ("Show it", Step::Show("wsl:Arch".to_owned())),
        ("Remove server", Step::Remove),
    ];
    let same = page(EnvState::Stopped, None, Some((why, &same)));
    assert_eq!(told(&same).2, buttons(&[("Show it", "show"), edit]));
    assert_eq!(
        row(&same, "server.add:ssh:a").cells[0].act,
        Some(Act::Server {
            id: "wsl:Arch".to_owned(),
            what: ServerAct::Show
        })
    );

    // The focus of a button that went is on what took its place; of a server that went, on the row that adds one.
    let shown = |page| Shown::new(page, Some("Environments"));
    let connect = "settings.server.connect:ssh:a";
    let cancel = shown(page(EnvState::Starting, None, None));
    assert_eq!(cancel.stand_in(connect), Some("settings.server.disconnect:ssh:a"));
    let gone = shown(page_with("", &[]));
    assert_eq!(
        gone.stand_in("settings.server.remove:ssh:a"),
        Some("settings.control:server.add")
    );
}
