//! Unit tests of app routing: the current app connection, the event target, `status.app` and who may push
//! `app.view` (AC-PROTO-37, AC-PROTO-39, AC-PROTO-40 decision parts).

use zookeepr_proto::ids::{ProjectId, TerminalId, WorktreeId};

use super::*;

fn conn(id: u64, role: Option<Role>, subscribed: bool) -> AppConn<'static> {
    AppConn {
        id,
        role,
        subscribed,
        view: None,
        focused: 0,
        place: Place::OverSsh,
    }
}

#[test]
fn the_newest_subscribed_app_connection_is_current() {
    let conns = [
        conn(1, Some(Role::App), true),
        conn(5, Some(Role::Cli), true),
        conn(3, Some(Role::App), false),
        conn(9, None, true),
        conn(2, Some(Role::App), true),
    ];
    assert_eq!(
        current(conns).map(|c| c.id),
        Some(2),
        "a second launch never displaces the running app"
    );
    let unsubscribed = [conn(1, Some(Role::App), false), conn(4, Some(Role::App), false)];
    assert_eq!(current(unsubscribed).map(|c| c.id), Some(4));
    assert_eq!(current([conn(4, Some(Role::Cli), true), conn(6, None, true)]), None);
    assert_eq!(current([]), None);
}

/// AC-SSH-76: of two apps on one core, what asks for a window goes where the user was last.
#[test]
fn the_app_the_user_looked_at_last_is_current() {
    let looked = |id, subscribed, focused| AppConn {
        focused,
        ..conn(id, Some(Role::App), subscribed)
    };
    let of = |conns: [AppConn<'static>; 3]| current(conns).map(|c| c.id);
    assert_eq!(
        of([looked(1, true, 7), looked(2, true, 4), looked(3, true, 0)]),
        Some(1)
    );
    assert_eq!(
        of([looked(1, true, 7), looked(2, true, 9), looked(3, true, 0)]),
        Some(2)
    );
    assert_eq!(
        of([looked(1, true, 0), looked(2, true, 0), looked(3, false, 9)]),
        Some(2)
    );
    // One that never said what it shows comes last, however new.
    let tray = AppView::default();
    let hidden = AppConn {
        view: Some(&tray),
        ..looked(1, true, 0)
    };
    assert_eq!(current([hidden, looked(2, true, 0)]).map(|c| c.id), Some(1));
}

/// AC-SSH-89: whose settings are in force.
#[test]
fn this_computers_app_leads_then_the_one_he_is_at_then_an_old_one_alone() {
    let view = |focused| AppView {
        visible: true,
        focused,
        ..AppView::default()
    };
    let (at, away) = (view(true), view(false));
    let app = |id, place, focused, view| AppConn {
        place,
        focused,
        view: Some(view),
        ..conn(id, Some(Role::App), true)
    };
    let of = |conns: &[AppConn<'static>]| leading(conns.iter().copied()).map(|c| c.id);
    let lead = |conns: &[AppConn<'_>]| leading(conns.iter().copied()).map(|c| c.id);
    let old = |id| AppConn {
        place: Place::Unsaid,
        ..conn(id, Some(Role::App), true)
    };
    let cli = conn(9, Some(Role::Cli), true);
    assert_eq!(
        lead(&[app(1, Place::Here, 0, &away), app(2, Place::OverSsh, 5, &at)]),
        Some(1)
    );
    assert_eq!(
        lead(&[app(1, Place::OverSsh, 4, &at), app(2, Place::OverSsh, 5, &at)]),
        Some(2)
    );
    assert_eq!(
        lead(&[app(1, Place::OverSsh, 4, &at), app(2, Place::OverSsh, 5, &away)]),
        None
    );
    assert_eq!(
        of(&[conn(1, Some(Role::App), true), cli]),
        None,
        "maybe the first of two"
    );
    assert_eq!(of(&[old(1), cli]), Some(1));
    assert_eq!(of(&[old(1), old(2)]), None);
    assert_eq!(of(&[old(1), conn(2, Some(Role::App), true)]), None);
    let says = |words: &[&str]| Place::of(&words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>());
    assert_eq!(says(&["app.asked", LOCAL_APP]), Place::Here);
    assert_eq!(says(&["app.asked", SSH_APP]), Place::OverSsh);
    assert_eq!(says(&["app.asked"]), Place::Unsaid);
}

#[test]
fn a_hello_replaces_the_older_connections_of_its_app_and_no_newer_one() {
    assert_eq!(older(7, []), Some(vec![]));
    assert_eq!(older(7, [3, 5]), Some(vec![3, 5]));
    assert_eq!(older(7, [3, 7]), Some(vec![3]), "itself stays");
    assert_eq!(older(7, [3, 9]), None, "its hello came late");
}

#[test]
fn events_go_only_to_a_subscribed_app() {
    assert_eq!(target(Some(&conn(3, Some(Role::App), true))), Some(3));
    assert_eq!(target(Some(&conn(3, Some(Role::App), false))), None);
    assert_eq!(target(None), None);
}

#[test]
fn status_follows_the_last_view() {
    assert_eq!(status(None), None);
    let bare = conn(1, Some(Role::App), true);
    assert_eq!(
        status(Some(&bare)),
        Some(AppStatus {
            visible_terminal: None,
            focused: false
        })
    );
    let t = TerminalId::from_u32(0x7a01_c3e2);
    let view = AppView {
        visible: true,
        focused: true,
        selected_project: Some(ProjectId::from_u32(1)),
        selected_worktree: None,
        visible_terminal: Some(t.clone()),
    };
    let viewed = AppConn {
        view: Some(&view),
        ..bare
    };
    assert_eq!(
        status(Some(&viewed)),
        Some(AppStatus {
            visible_terminal: Some(t),
            focused: true
        })
    );
}

#[test]
fn only_the_app_role_pushes_a_view() {
    assert!(may_view(Some(Role::App)));
    for role in [None, Some(Role::Cli), Some(Role::Keepalive), Some(Role::Reporter)] {
        assert!(!may_view(role));
    }
}

#[test]
fn focus_requested_names_the_environment() {
    let body = focus_requested(
        "wsl:Ubuntu",
        Some(ProjectId::from_u32(1)),
        Some(WorktreeId::from_u32(2)),
        Some(TerminalId::from_u32(3)),
    );
    assert_eq!(
        body,
        EventBody::FocusRequested(FocusRequested {
            env: "wsl:Ubuntu".to_owned(),
            project: Some(ProjectId::from_u32(1)),
            worktree: Some(WorktreeId::from_u32(2)),
            terminal: Some(TerminalId::from_u32(3)),
        })
    );
}
