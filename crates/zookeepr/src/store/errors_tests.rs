//! Fault point names, quarantine naming and the publish and load errors' messages and sources.

use super::*;

#[test]
fn fault_points_have_their_documented_spelling() {
    let names: Vec<&str> = FaultPoint::ALL.iter().map(|p| p.name()).collect();
    assert_eq!(
        names,
        [
            "store.after_tmp",
            "store.after_bak",
            "store.mid_replace",
            "store.before_dirsync"
        ]
    );
}

#[test]
fn quarantine_never_overwrites_an_existing_corrupt_file() {
    let (fs, _clock, e) = setup();
    let taken = Path::new("/s/workspace.json.corrupt-1000");
    fs.put(taken, b"older evidence");
    fs.put(&file(), b"garbage");
    let to = quarantine(&e, &file()).expect("quarantine");
    assert_eq!(to, Path::new("/s/workspace.json.corrupt-1000-1"));
    assert_eq!(fs.get(taken), Some(b"older evidence".to_vec()));
    assert_eq!(fs.get(&to), Some(b"garbage".to_vec()));
    assert!(!fs.exists(&file()));
}

#[test]
fn quarantine_reports_a_real_io_error_instead_of_searching_on() {
    let (_fs, _clock, e) = setup();
    let err = quarantine(&e, &file()).expect_err("nothing to move");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn an_unrelated_create_error_is_reported_not_retried_as_a_stale_leftover() {
    let (fs, _clock, e) = setup();
    fs.err_at_op(0);
    let err = publish(&e, &file(), &bytes(&["new"])).expect_err("io error");
    assert_eq!(err.stage, Stage::Temp);
    assert_eq!(err.source.to_string(), "injected io error");
}

#[test]
fn publish_error_displays_stage_and_cause_and_exposes_the_source() {
    let (fs, _clock, e) = setup();
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    let err = publish(&e, &file(), &bytes(&["new"])).expect_err("fault");
    assert_eq!(err.to_string(), "state write failed at Temp: injected store.after_tmp");
    let source = std::error::Error::source(&err).expect("source");
    assert_eq!(source.to_string(), "injected store.after_tmp");
}

#[test]
fn load_errors_display_the_file_and_the_cause() {
    // Io: the filesystem cannot be read.
    let (fs, _clock, e) = setup();
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Crash);
    assert!(publish(&e, &file(), &bytes(&["x"])).is_err());
    let err = load::<Doc>(&e, &file(), &V1).expect_err("dead fs");
    assert_eq!(err.to_string(), "cannot read /s/workspace.json: process is dead");

    // TooNew.
    let (fs, _clock, e) = setup();
    fs.put(&file(), br#"{"version":2,"projects":[]}"#);
    let err = load::<Doc>(&e, &file(), &V1).expect_err("too new");
    assert_eq!(
        err.to_string(),
        "/s/workspace.json has version 2, this build supports up to 1"
    );

    // MigrationWrite.
    let (fs, _clock, e) = setup();
    fs.put(&file(), br#"{"version":1,"title":"zoo"}"#);
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    let err = load::<Doc3>(&e, &file(), &V3).expect_err("cannot publish");
    assert_eq!(
        err.to_string(),
        "cannot publish the migrated state: state write failed at Temp: injected store.after_tmp"
    );
}

#[test]
fn a_missing_primary_is_named_in_the_recovery_problems() {
    let (fs, _clock, e) = setup();
    fs.put(&bak_path(&file()), &bytes(&["a"]));
    let loaded = load_doc(&e);
    assert_eq!(
        loaded.report.problems,
        ["/s/workspace.json is missing", "recovered from /s/workspace.json.bak"]
    );

    let (fs, _clock, e) = setup();
    fs.put(&file(), &bytes(&["a"]));
    assert!(load_doc(&e).report.problems.is_empty());
    drop(fs);

    let (fs, _clock, e) = setup();
    fs.put(&bak_path(&file()), b"garbage");
    let loaded = load_doc(&e);
    assert_eq!(loaded.report.problems.len(), 2, "{:?}", loaded.report.problems);
    assert_eq!(loaded.report.problems[0], "/s/workspace.json is missing");
}

/// A file that did not load is kept beside, whether or not it has a `.bak`; until that worked nothing is written over it.
#[test]
fn an_unread_file_is_kept_before_the_first_write() {
    let (fs, _clock, e) = setup();
    let kept = Path::new("/s/workspace.json.corrupt-1000");
    fs.put(&file(), b"unread");
    let writer = Writer::over_unread(e, file());
    fs.err_at_op(fs.ops());
    let err = writer.commit(&bytes(&["new"])).expect_err("not kept");
    assert_eq!(err.stage, Stage::Backup);
    assert_eq!(fs.names(), ["workspace.json"]);
    assert_eq!(fs.get(&file()), Some(b"unread".to_vec()));
    writer.commit(&bytes(&["new"])).expect("there is no .bak to keep");
    assert_eq!(fs.get(kept), Some(b"unread".to_vec()));
    assert_eq!(fs.get(&file()), Some(bytes(&["new"])));
}

/// The error list has what is logged as an error: a state that is gone, not one that came back from its `.bak`.
#[test]
fn only_a_lost_state_is_logged_as_an_error() {
    let errors = |bak: &[u8]| {
        let (fs, _clock, e) = setup();
        fs.put(&file(), b"garbage");
        fs.put(&bak_path(&file()), bak);
        let report = load_doc(&e).report;
        let (mut log, writer) = std::io::pipe().expect("a pipe");
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::ERROR)
            .with_writer(Arc::new(writer))
            .finish();
        tracing::subscriber::with_default(subscriber, || report.log(&file()));
        std::io::read_to_string(&mut log).expect("UTF-8")
    };
    assert_eq!(errors(&bytes(&["old"])), "");
    let lost = errors(b"garbage too");
    assert!(lost.contains("workspace.json is unusable"), "{lost}");
    assert!(lost.contains("workspace.json.bak is unusable"), "{lost}");
}
