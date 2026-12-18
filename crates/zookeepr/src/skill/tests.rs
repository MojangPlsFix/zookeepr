//! Unit tests of the skill stub decisions (AC-SKILL-12 classification, AC-SKILL-13…16 steps, AC-SKILL-20/21
//! replies).

use std::io;
use std::path::PathBuf;

use zookeepr_proto::error::ErrorCode;
use zookeepr_proto::layout::{SkillRoots, hash8};
use zookeepr_proto::skill::{SkillRow, SkillState, SkillTarget};

use super::*;

const EARLIER: &str = "---\nname: zookeepr\n---\n<!-- zookeepr:managed v1 -->\nRun `zookeepr skill`.\n";

fn read(bytes: &str) -> io::Result<Option<Vec<u8>>> {
    Ok(Some(bytes.as_bytes().to_vec()))
}

#[test]
fn the_stub_is_the_sealed_source_with_its_marker_line() {
    assert!(SOURCE.ends_with('\n'));
    assert!(
        SOURCE.lines().any(|line| line == MARKER),
        "the source must keep the marker line"
    );
    assert_eq!(stub(), format!("{SOURCE}<!-- zookeepr:digest {} -->\n", hash8(SOURCE)));
    assert_eq!(seal("a\n"), format!("a\n<!-- zookeepr:digest {} -->\n", hash8("a\n")));
}

#[test]
fn classifies_the_four_states() {
    let current = stub();
    assert_eq!(classify(&Ok(None), &current), SkillState::NotInstalled);
    assert_eq!(classify(&read(&current), &current), SkillState::Installed);
    assert_eq!(classify(&read(&seal(EARLIER)), &current), SkillState::UpdateAvailable);
    // Unmarked: the user's own skill, sealed or not.
    assert_eq!(classify(&read("# my skill\n"), &current), SkillState::Modified);
    assert_eq!(classify(&read(&seal("# my skill\n")), &current), SkillState::Modified);
    // Marked, but edited after the seal, before it, or with the seal removed.
    let edited = seal(EARLIER).replace("Run", "Please run");
    assert_eq!(classify(&read(&edited), &current), SkillState::Modified);
    assert_eq!(
        classify(&read(&format!("{}extra\n", seal(EARLIER))), &current),
        SkillState::Modified
    );
    assert_eq!(classify(&read(EARLIER), &current), SkillState::Modified);
    assert_eq!(
        classify(&read(&current.replace("zookeepr skill", "zk skill")), &current),
        SkillState::Modified
    );
    // A seal that is not this file's, a malformed seal line, and bytes that are not text.
    let foreign = format!("{EARLIER}<!-- zookeepr:digest {} -->\n", hash8("other"));
    assert_eq!(classify(&read(&foreign), &current), SkillState::Modified);
    let truncated = seal(EARLIER);
    assert_eq!(
        classify(&read(&truncated[..truncated.len() - 1]), &current),
        SkillState::Modified
    );
    assert_eq!(
        classify(&read(&format!("{EARLIER} -->\n")), &current),
        SkillState::Modified
    );
    assert_eq!(classify(&Ok(Some(vec![0xff, 0xfe])), &current), SkillState::Modified);
    // Unreadable: cannot be proven ours.
    let denied = Err(io::Error::from(io::ErrorKind::PermissionDenied));
    assert_eq!(classify(&denied, &current), SkillState::Modified);
}

#[test]
fn the_marker_must_be_a_whole_line_of_the_sealed_body() {
    let current = stub();
    let inline = seal("---\nname: zookeepr\n---\nsee <!-- zookeepr:managed v1 --> here\n");
    assert_eq!(classify(&read(&inline), &current), SkillState::Modified);
    let crlf = seal("---\r\n<!-- zookeepr:managed v1 -->\r\nbody\r\n");
    assert_eq!(classify(&read(&crlf), &current), SkillState::UpdateAvailable);
}

#[test]
fn targets_are_one_or_both_in_reply_order() {
    use SkillTarget::{Agents, Claude};
    assert_eq!(Op::Status.targets(), &[Claude, Agents]);
    assert_eq!(Op::Install(None).targets(), &[Claude, Agents]);
    assert_eq!(Op::Remove(None).targets(), &[Claude, Agents]);
    assert_eq!(Op::Install(Some(Claude)).targets(), &[Claude]);
    assert_eq!(Op::Install(Some(Agents)).targets(), &[Agents]);
    assert_eq!(Op::Remove(Some(Claude)).targets(), &[Claude]);
    assert_eq!(Op::Remove(Some(Agents)).targets(), &[Agents]);
}

#[test]
fn roots_by_target() {
    let roots = SkillRoots {
        claude: PathBuf::from("/c/zookeepr"),
        agents: PathBuf::from("/a/zookeepr"),
    };
    assert_eq!(root(&roots, SkillTarget::Claude), PathBuf::from("/c/zookeepr"));
    assert_eq!(root(&roots, SkillTarget::Agents), PathBuf::from("/a/zookeepr"));
}

#[test]
fn only_unedited_stubs_are_managed() {
    use SkillState::{Installed, Modified, NotInstalled, UpdateAvailable};
    assert_eq!(
        [NotInstalled, Installed, UpdateAvailable, Modified].map(managed),
        [false, true, true, false]
    );
}

#[test]
fn steps_never_touch_a_modified_file() {
    use SkillState::{Installed, Modified, NotInstalled, UpdateAvailable};
    let install = Op::Install(None);
    let remove = Op::Remove(Some(SkillTarget::Agents));
    for state in [NotInstalled, Installed, UpdateAvailable, Modified] {
        assert_eq!(step(Op::Status, state), Step::Keep, "{state:?}");
    }
    assert_eq!(step(install, NotInstalled), Step::Write);
    assert_eq!(step(install, UpdateAvailable), Step::Write);
    assert_eq!(step(install, Installed), Step::Keep);
    assert_eq!(step(install, Modified), Step::Conflict);
    assert_eq!(step(remove, Installed), Step::Delete);
    assert_eq!(step(remove, UpdateAvailable), Step::Delete);
    assert_eq!(step(remove, NotInstalled), Step::Keep);
    assert_eq!(step(remove, Modified), Step::Conflict);
}

#[test]
fn settle_reports_the_state_after_the_step() {
    use SkillState::{Installed, Modified, NotInstalled, UpdateAvailable};
    let failed = || Err(io::Error::other("denied"));
    let done = || Ok(Outcome::Done);
    let conflict = || Some(Failure::Conflict("p".into()));
    assert_eq!(settle(Step::Keep, Installed, done(), "p"), (Installed, None));
    assert_eq!(settle(Step::Keep, NotInstalled, failed(), "p"), (NotInstalled, None));
    assert_eq!(settle(Step::Conflict, Modified, done(), "p"), (Modified, conflict()));
    assert_eq!(settle(Step::Write, UpdateAvailable, done(), "p"), (Installed, None));
    assert_eq!(settle(Step::Delete, UpdateAvailable, done(), "p"), (NotInstalled, None));
    // Changed underneath: left as found, a conflict.
    for step in [Step::Write, Step::Delete] {
        assert_eq!(
            settle(step, Installed, Ok(Outcome::Changed), "p"),
            (Modified, conflict())
        );
    }
    let io = |state| {
        (
            state,
            Some(Failure::Io {
                path: "p".into(),
                error: "denied".into(),
            }),
        )
    };
    assert_eq!(settle(Step::Write, NotInstalled, failed(), "p"), io(NotInstalled));
    assert_eq!(settle(Step::Delete, Installed, failed(), "p"), io(Installed));
}

#[test]
fn reply_rows_or_the_first_failure_io_before_conflict() {
    let row = |target, state| SkillRow {
        target,
        path: format!("/{target:?}/SKILL.md"),
        state,
    };
    let rows = vec![
        row(SkillTarget::Claude, SkillState::Installed),
        row(SkillTarget::Agents, SkillState::NotInstalled),
    ];
    assert_eq!(reply(rows.clone(), &[]).map(|s| s.targets), Ok(rows.clone()));

    let conflict = Failure::Conflict("/c/SKILL.md".into());
    let io = Failure::Io {
        path: "/a/SKILL.md".into(),
        error: "denied".into(),
    };
    let err = reply(rows.clone(), std::slice::from_ref(&conflict)).unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert!(err.message.contains("/c/SKILL.md"), "{}", err.message);
    assert_eq!(err.hint.as_deref(), Some("edit or delete /c/SKILL.md yourself"));

    for failures in [vec![conflict.clone(), io.clone()], vec![io, conflict]] {
        let err = reply(rows.clone(), &failures).unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert_eq!(err.message, "cannot update the skill: denied");
        assert_eq!(err.hint.as_deref(), Some("/a/SKILL.md"));
    }
}
