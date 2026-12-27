use super::*;

#[test]
fn the_answer_says_what_is_left_to_do() {
    for (linger, left, state) in [
        (Linger::On, false, LingerState::Kept),
        (Linger::On, true, LingerState::NextStart),
        (Linger::NoTool, true, LingerState::NoLoginctl),
        (Linger::Refused, true, LingerState::NotAllowed),
    ] {
        assert_eq!(answer(linger, left), LingerResult { state });
    }
}

#[test]
fn what_belongs_to_the_instance_moves_and_nothing_else() {
    let proc = |pid, parent, marked| Proc {
        pid,
        parent,
        own: true,
        in_session: true,
        marked,
    };
    let procs = [
        proc(10, 1, false),  // sshd's part that runs as the user
        proc(11, 10, false), // the bridge
        proc(20, 1, true),   // the core
        proc(21, 1, true),   // a holder
        proc(22, 21, true),  // a shell
        proc(23, 22, false), // `env -i make`
        proc(24, 23, false), // its child
        proc(25, 1, true),   // a program whose parent ended
        Proc {
            own: false,
            ..proc(26, 22, true)
        }, // `sudo`
        Proc {
            in_session: false,
            ..proc(27, 1, true)
        }, // there already
        proc(30, 31, false), // two that name each other, as reused pids may
        proc(31, 30, false),
    ];
    assert_eq!(to_move(&procs), [20, 21, 22, 23, 24, 25]);
    assert_eq!(to_move(&[]), Vec::<u32>::new());
}

#[test]
fn a_unit_is_named_as_its_manager_names_it() {
    let path = "/user.slice/user-1004.slice/user@1004.service/app.slice/zk.scope";
    let want = Some(("user@1004.service", "/app.slice/zk.scope"));
    assert_eq!(manager_path(&format!("0::{path}\n")), want);
    assert_eq!(
        manager_path(&format!("9:pids:/user.slice\n1:name=systemd:{path}\n0::/\n")),
        want
    );
    assert_eq!(manager_path("0::/user.slice/user-1004.slice/session-4.scope\n"), None);
    assert_eq!(manager_path("0::/user@1.slice/x\n"), None);
    assert_eq!(
        manager_path("0::/user.slice/user@1004.service\n"),
        None,
        "the manager itself is no unit of it"
    );
}
