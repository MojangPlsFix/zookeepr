use super::*;

fn place(home: &Path) -> Place {
    let env = [
        ("PATH", "/usr/bin:/bin"),
        ("NPM_TOKEN", "abcdefgh"),
        ("GH_TOKEN", "short"),
        ("ZOOKEEPR_BIN_DIR", "/nowhere"),
    ];
    let env = env.map(|(name, value)| (name.into(), value.into())).to_vec();
    Place::new(env, home.to_owned(), Some(home.to_owned()))
}

#[test]
fn looks_are_an_hour_apart_until_one_says_when() {
    let service = Service::default();
    assert!(service.take_look(5));
    assert!(!service.take_look(5) && !service.take_look(4 + RETRY_MS));
    assert!(service.take_look(5 + RETRY_MS));
    // Nothing is installed: an hourly look finds what is installed later.
    service.looked(&[], 5 + RETRY_MS);
    assert!(service.take_look(5 + 2 * RETRY_MS));
}

#[test]
fn variables_named_like_secrets_are_hidden() {
    assert_eq!(place(Path::new("/")).secrets(), ["abcdefgh"]);
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::PermissionsExt;

    use zookeepr_proto::statefile::StateFile;

    use super::*;
    use crate::agent::scratch::Scratch;
    use crate::agent::update::store::DAY_MS;
    use crate::usage::http::{Fixture, Response, TransportError};

    /// A harness that is the shell script `body`, in a scratch home.
    fn installed(home: &Path, body: &str) -> Located {
        let file = home.join("pi");
        std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        Located::at(Harness::Pi, &file, "/only:/usr/bin:/bin")
    }

    fn look_at(home: &Path, body: &str) -> Found {
        let stop = AtomicBool::new(false);
        look(Harness::Pi, installed(home, body), None, &place(home), &stop)
    }

    #[test]
    fn the_version_comes_from_its_output_on_the_path_it_was_found_on() {
        let home = Scratch::new("look");
        let found = look_at(
            home.path(),
            "echo 9.9.9 >&2; [ \"$1 $PATH\" = \"--version /only:/usr/bin:/bin\" ] && echo pi 1.2.3",
        );
        assert_eq!(found.version.unwrap().to_string(), "1.2.3");
        assert!(found.manual.is_none(), "{:?}", found.manual);
        assert_eq!(found.published.unwrap().url, "https://pi.dev/api/latest-version");
        assert_eq!(look_at(home.path(), "echo soon").version, None);
    }

    /// `--version` would run from the files its updater is replacing.
    #[test]
    fn a_harness_that_is_being_updated_is_not_run() {
        let home = Scratch::new("updating");
        let service = Service::default();
        let place = place(home.path());
        let look = |body: &str| service.look(Harness::Pi, || Some(installed(home.path(), body)), None, &place);
        let shown = |found: Found| (found.version.unwrap().to_string(), found.updating);
        assert_eq!(shown(look("echo 1.1.0").unwrap()), ("1.1.0".to_owned(), false));
        let update = service.gate.update(Harness::Pi).unwrap();
        let ran = home.path().join("ran");
        let body = format!("touch '{}'; echo 1.2.0", ran.display());
        assert_eq!(shown(look(&body).unwrap()), ("1.1.0".to_owned(), true));
        assert!(!ran.exists());
        drop(update);
        assert_eq!(shown(look(&body).unwrap()), ("1.2.0".to_owned(), false));
    }

    /// The install is judged by the file behind the link on `PATH`.
    #[test]
    fn a_link_into_a_package_managers_folder_is_its_install() {
        let home = Scratch::new("managed");
        let bin = home.path().join("Cellar/pi/1.0.0/bin");
        std::fs::create_dir_all(&bin).unwrap();
        installed(&bin, "echo 1.0.0");
        let link = home.path().join("pi");
        std::os::unix::fs::symlink(bin.join("pi"), &link).unwrap();
        let located = Located::at(Harness::Pi, &link, "/usr/bin:/bin");
        let stop = AtomicBool::new(false);
        let found = look(Harness::Pi, located, None, &place(home.path()), &stop);
        assert_eq!(found.manual.unwrap().command.as_deref(), Some("brew upgrade pi"));
    }

    #[test]
    fn an_updater_ends_with_its_last_lines() {
        let home = Scratch::new("updater");
        let run = |body: &str, stop| {
            let found = look_at(home.path(), body);
            let updates = found.updates.unwrap();
            run_updater(
                &found,
                updates,
                &place(home.path()),
                &AtomicBool::new(stop),
                &|_| Ok(()),
            )
        };
        let (end, lines) = run("echo \"$1 $PWD $NPM_TOKEN\"; echo err >&2; exit 4", false);
        assert_eq!(end, End::Exited(Some(4)));
        assert!(
            lines.contains(&"update ~ ***".to_owned()) && lines.contains(&"err".to_owned()),
            "{lines:?}"
        );
        assert_eq!(run("[ \"$1\" = update ] && sleep 60", true).0, End::Stopped);
    }

    fn reply(text: &str) -> Result<Response, TransportError> {
        Ok(Response::new(200, format!(r#"{{"version":"{text}"}}"#)))
    }

    #[test]
    fn publishers_are_asked_daily_and_their_answers_survive_a_restart() {
        let home = Scratch::new("answers");
        let file = home.path().join("agent-versions.json");
        let env = store::Env::system();
        let found = [look_at(home.path(), "echo 1.1.0")];
        let latest = |service: &Service| service.latest(&found[0]).map(|(v, at)| (v.to_string(), at));

        let offline = Service::default();
        offline.open(&env, &file);
        offline.connect(None);
        offline.ask(&found, 7);
        assert!(!offline.online() && latest(&offline).is_none() && !file.exists());

        let first = Arc::new(Fixture::new().reply(reply("1.2.0")));
        let service = Service::default();
        service.open(&env, &file);
        service.connect(Some(first.clone()));
        assert!(service.online());
        service.ask(&found, 7);
        service.ask(&found, 6 + DAY_MS);
        assert_eq!(
            (latest(&service), first.requests().len()),
            (Some(("1.2.0".to_owned(), 7)), 1)
        );
        assert!(first.requests()[0].headers.is_empty());
        // The next background look is due with the answer's end.
        service.looked(&found, 7);
        assert!(!service.take_look(6 + DAY_MS) && service.take_look(7 + DAY_MS));

        let answers = [Ok(Response::new(500, r#"{"version":"9.9.9"}"#)), reply("1.3.0")];
        let next = Arc::new(answers.into_iter().fold(Fixture::new(), Fixture::reply));
        let service = Service::default();
        service.open(&env, &file);
        service.connect(Some(next.clone()));
        assert_eq!(latest(&service), Some(("1.2.0".to_owned(), 7)), "read back");
        let later = 7 + DAY_MS;
        service.ask(&found, later);
        assert_eq!(latest(&service), Some(("1.2.0".to_owned(), 7)), "an error is no answer");
        service.ask(&found, later + RETRY_MS);
        assert_eq!(latest(&service), Some(("1.3.0".to_owned(), later + RETRY_MS)));
        assert_eq!(next.requests().len(), 2);
    }

    /// A start knows what is outdated from what was read last, with nothing run and nobody asked.
    #[test]
    fn the_next_core_knows_an_outdated_harness() {
        let home = Scratch::new("outdated");
        let file = home.path().join("agent-versions.json");
        let env = store::Env::system();
        let next = || {
            let service = Service::default();
            service.open(&env, &file);
            let known = service.outdated(Harness::Pi);
            known.map(|(from, to)| (from.to_string(), to.to_string()))
        };
        let service = Service::default();
        service.open(&env, &file);
        service.connect(Some(Arc::new(Fixture::new().reply(reply("1.2.0")))));
        let found = look_at(home.path(), "echo 1.1.0");
        service.ask(std::slice::from_ref(&found), 7);
        assert_eq!(next(), Some(("1.1.0".to_owned(), "1.2.0".to_owned())));
        service.note_installed(&found, version::find("1.2.0").as_ref());
        assert_eq!(next(), None, "updated since");
        let managed = Found {
            manual: Some(Manual::default()),
            ..found
        };
        service.note_installed(&managed, version::find("1.1.0").as_ref());
        assert_eq!(next(), None, "not zookeepr's to update");
    }

    /// The end of the core ends its reads: what they did not find is not kept, on neither way there.
    #[test]
    fn a_read_the_core_stopped_says_nothing() {
        let home = Scratch::new("stopped");
        let file = home.path().join("agent-versions.json");
        let service = Service::default();
        service.open(&store::Env::system(), &file);
        let answers = [reply("1.2.0"), reply("1.3.0")];
        service.connect(Some(Arc::new(answers.into_iter().fold(Fixture::new(), Fixture::reply))));
        let found = look_at(home.path(), "echo 1.1.0");
        service.ask(std::slice::from_ref(&found), 7);
        let known = |service: &Service| {
            service
                .outdated(Harness::Pi)
                .map(|(from, to)| (from.to_string(), to.to_string()))
        };
        assert_eq!(known(&service), Some(("1.1.0".to_owned(), "1.2.0".to_owned())));
        service.close();
        let unread = Found { version: None, ..found };
        service.note_installed(&unread, None);
        service.ask(&[unread], 7 + DAY_MS);
        assert_eq!(known(&service), Some(("1.1.0".to_owned(), "1.3.0".to_owned())));
    }

    /// An updater is in the file while it runs, so the core after one that died finds it and waits for its end.
    #[test]
    fn a_running_updater_is_found_by_the_next_core() {
        let home = Scratch::new("left");
        let file = home.path().join("agent-versions.json");
        let env = store::Env::system();
        let service = Arc::new(Service::default());
        service.open(&env, &file);
        let found = look_at(
            home.path(),
            // The session's leader is ended last, so it must not end by itself when its child does.
            "[ \"$1\" = update ] || exit 0; sleep 60 & touch began; exec sleep 60",
        );
        let updates = found.updates.unwrap();
        let running = {
            let (service, place) = (Arc::clone(&service), place(home.path()));
            std::thread::spawn(move || service.run(&found, updates, &place, 1_000).0)
        };
        while !home.path().join("began").exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let next = Service::default();
        next.open(&env, &file);
        let left = next.left();
        assert_eq!(left.len(), 1);
        let limit = u64::try_from(update_timeout().as_millis()).unwrap();
        assert_eq!((left[0].harness, left[0].until_ms), (Harness::Pi, 1_000 + limit));
        assert!(left[0].runs());
        left[0].end();
        assert_eq!(running.join().unwrap(), End::Exited(None));
        assert!(!left[0].runs());
        assert!(
            !std::fs::read_to_string(&file).unwrap().contains("updaters"),
            "forgotten"
        );
        let after = Service::default();
        after.open(&env, &file);
        assert!(after.left().is_empty());
    }

    /// What a newer build keeps in the file stays; this one keeps its answers to itself.
    #[test]
    fn a_newer_builds_answers_are_left_alone() {
        let home = Scratch::new("newer");
        let file = home.path().join("agent-versions.json");
        let newer = format!(r#"{{"version":{}}}"#, StateFile::AgentVersions.version() + 1);
        std::fs::write(&file, &newer).unwrap();
        let found = [look_at(home.path(), "echo 1.1.0")];
        let service = Service::default();
        let transport = Arc::new(Fixture::new().reply(reply("1.2.0")));
        service.open(&store::Env::system(), &file);
        service.connect(Some(transport));
        service.ask(&found, 7);
        assert!(service.latest(&found[0]).is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), newer);
    }

    /// An updater that the next core would not know of never starts.
    #[test]
    fn no_updater_runs_without_a_record() {
        let home = Scratch::new("unrecorded");
        let found = look_at(home.path(), "[ \"$1\" = update ] && touch began");
        let updates = found.updates.unwrap();
        let service = Service::default();
        assert!(!service.records());
        assert_eq!(service.run(&found, updates, &place(home.path()), 1_000).0, End::Broken);
        assert!(!home.path().join("began").exists());
        service.open(&store::Env::system(), &home.path().join("agent-versions.json"));
        assert!(service.records());
        assert_eq!(
            service.run(&found, updates, &place(home.path()), 1_000).0,
            End::Exited(Some(0))
        );
        assert!(home.path().join("began").exists());
    }
}

#[test]
fn the_end_of_the_core_stops_what_runs_and_lets_nothing_begin() {
    let service = Service::default();
    service.close();
    assert!(service.stop.load(Ordering::Acquire));
    assert!(service.gate.update(Harness::Pi).is_err());
}
