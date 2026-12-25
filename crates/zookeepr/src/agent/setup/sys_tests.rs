//! The setup on real directories: one instance with its own harness and skill folders, and two that share a home.

use std::fs;

use zookeepr_proto::setup::{SetupAction, SetupOutcome, SetupState};

use super::*;
use crate::agent::hooks::ext;
use crate::agent::scratch::Scratch;
use crate::skill::{seal, stub};

const ALL: [Harness; 5] = harness::ALL;
const EDITED: &str = "# my own skill\n";

/// An instance under `base` whose state is in `base/<name>`.
fn place(base: &Path, name: &str) -> Place {
    let home = base.join(name);
    fs::create_dir_all(home.join("state")).unwrap();
    Place {
        isolated: Some(home.clone()),
        home: base.join("user"),
        state: home.join("state"),
        instance: home.clone(),
        instance8: name.to_owned(),
        own_skills: Some(SkillRoots {
            claude: home.join("skills/claude/zookeepr"),
            agents: home.join("skills/agents/zookeepr"),
        }),
        probe: None,
    }
}

/// The state and action of each row, and its reason.
fn told(status: &SetupStatus) -> Vec<(&str, SetupState, Option<SetupAction>)> {
    status
        .harnesses
        .iter()
        .map(|row| (row.harness.as_str(), row.state, row.action))
        .collect()
}

fn offers(status: &SetupStatus) -> bool {
    !status.offered().is_empty()
}

fn state_of(status: &SetupStatus, harness: Harness) -> SetupState {
    let row = status.harnesses.iter().find(|row| row.harness == harness.key());
    row.unwrap_or_else(|| panic!("no row {}", harness.key())).state
}

fn start(place: &Place, found: &[Harness]) {
    follow(place, || place.site(), || found.to_vec(), true);
}

/// Every file below `dir` with its text.
fn files(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut all = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all.extend(files(&path));
        } else {
            all.push((path.clone(), fs::read_to_string(&path).unwrap()));
        }
    }
    all.sort();
    all
}

#[test]
fn a_fresh_system_gets_nothing_until_the_user_installs() {
    let tmp = Scratch::new("setup-fresh");
    let place = place(tmp.path(), "one");
    start(&place, &ALL);
    let fresh = status(&place.site(), &ALL, true);
    assert!(offers(&fresh) && !fresh.answered && !fresh.hooks_off);
    assert!(fresh.harnesses.iter().all(|row| row.state == SetupState::NotInstalled));
    assert_eq!(files(tmp.path()), [], "a status or a start wrote something");
    // Only what is on the system has a row.
    let two = status(&place.site(), &[Harness::Codex, Harness::Pi], true);
    assert_eq!(two.harnesses.len(), 2);

    let done = install(&place.site(), &ALL, true, None).unwrap();
    assert!(done.answered && !offers(&done));
    for row in &done.harnesses {
        assert_eq!(
            (row.state, row.outcome),
            (SetupState::Installed, Some(SetupOutcome::Done)),
            "{row:?}"
        );
        assert!(
            row.paths.len() == 2 && row.paths.iter().all(|path| Path::new(path).is_file()),
            "{row:?}"
        );
    }
    // A second one has nothing to do.
    let before = files(tmp.path());
    let again = install(&place.site(), &ALL, true, None).unwrap();
    assert!(again.harnesses.iter().all(|row| row.outcome.is_none()));
    assert_eq!(files(tmp.path()), before);
}

#[test]
fn removed_stays_removed_and_leaves_the_shared_skill_to_the_others() {
    let tmp = Scratch::new("setup-remove");
    let place = place(tmp.path(), "one");
    let skill = place.site().skills.agents.join("SKILL.md");
    install(&place.site(), &ALL, true, None).unwrap();
    let removed = |harness| remove(&place.site(), &ALL, true, harness).unwrap();

    let after = removed(Harness::Codex);
    assert_eq!(state_of(&after, Harness::Codex), SetupState::NotInstalled);
    assert_eq!(state_of(&after, Harness::Pi), SetupState::Installed);
    assert!(skill.is_file() && !offers(&after));
    start(&place, &ALL);
    let restarted = status(&place.site(), &ALL, true);
    assert_eq!(told(&restarted), told(&after));

    removed(Harness::Omp);
    removed(Harness::Pi);
    assert!(skill.is_file());
    let last = removed(Harness::OpenCode);
    assert!(!skill.exists(), "the last of them takes the skill");
    start(&place, &ALL);
    assert!(!skill.exists());
    assert_eq!(told(&status(&place.site(), &ALL, true)), told(&last));
    assert_eq!(state_of(&last, Harness::Claude), SetupState::Installed);
}

/// What alpha 2 left: every hook, no skill, no record.
#[test]
fn an_earlier_builds_hooks_stay_as_they_are_until_the_user_answers() {
    let tmp = Scratch::new("setup-alpha2");
    let place = place(tmp.path(), "one");
    place.site().install_hooks(&ALL);
    let old = ext::text(Harness::Pi).replace("ZOOKEEPR_INTEGRATION_VERSION=1", "ZOOKEEPR_INTEGRATION_VERSION=0");
    fs::write(place.roots().pi.join(ext::FILE), &old).unwrap();
    let before = files(tmp.path());
    start(&place, &ALL);
    let found = status(&place.site(), &ALL, true);
    assert_eq!(files(tmp.path()), before, "written before the user agreed");
    assert!(offers(&found) && !found.answered);
    let update = |row: &SetupRow| row.state == SetupState::UpdateAvailable && row.action == Some(SetupAction::Update);
    assert!(found.harnesses.iter().all(update), "{found:?}");

    // "Not now": still theirs, still there, and never offered again.
    let declined = answer(&place.site(), &ALL, true, Answer::NotNow).unwrap();
    assert!(declined.answered && !offers(&declined));
    start(&place, &ALL);
    assert!(!offers(&status(&place.site(), &ALL, true)));
    let hooks = |files: Vec<(PathBuf, String)>| -> Vec<(PathBuf, String)> {
        files
            .into_iter()
            .filter(|(path, _)| !path.starts_with(&place.state))
            .collect()
    };
    assert_eq!(hooks(files(tmp.path())), before);

    let done = install(&place.site(), &ALL, true, None).unwrap();
    assert!(
        done.harnesses.iter().all(|row| row.state == SetupState::Installed),
        "{done:?}"
    );
}

#[test]
fn both_parts_follow_the_running_build_but_never_an_edited_skill() {
    let tmp = Scratch::new("setup-follow");
    let place = place(tmp.path(), "one");
    install(&place.site(), &ALL, true, None).unwrap();
    let site = place.site();
    let (claude, agents) = (site.skills.claude.join("SKILL.md"), site.skills.agents.join("SKILL.md"));
    let extension = site.roots.pi.join(ext::FILE);
    let earlier = "// installed by zookeepr\n// ZOOKEEPR_INTEGRATION=pi\n// old\n";
    let age = || {
        fs::write(&extension, earlier).unwrap();
        fs::write(
            &claude,
            seal("---\nname: zookeepr\n---\n<!-- zookeepr:managed v1 -->\nold\n"),
        )
        .unwrap();
        fs::write(&agents, EDITED).unwrap();
    };
    age();
    start(&place, &ALL);
    assert_eq!(fs::read_to_string(&extension).unwrap(), ext::text(Harness::Pi));
    assert_eq!(fs::read_to_string(&claude).unwrap(), stub());
    assert_eq!(fs::read_to_string(&agents).unwrap(), EDITED);
    let now = status(&place.site(), &ALL, true);
    assert_eq!(state_of(&now, Harness::Claude), SetupState::Installed);
    assert_eq!(state_of(&now, Harness::Pi), SetupState::Modified);

    // Set up all does the same, and says which ones stay the user's.
    age();
    let done = install(&place.site(), &ALL, true, None).unwrap();
    let outcomes: Vec<_> = done.harnesses.iter().map(|row| row.outcome).collect();
    let modified = Some(SetupOutcome::Modified);
    assert_eq!(
        outcomes,
        [Some(SetupOutcome::Done), modified, modified, modified, modified]
    );
    assert_eq!(fs::read_to_string(&extension).unwrap(), ext::text(Harness::Pi));
    // Remove takes the hooks and leaves the user's file.
    for harness in [Harness::Codex, Harness::Omp, Harness::Pi, Harness::OpenCode] {
        remove(&place.site(), &ALL, true, harness).unwrap();
    }
    assert!(!extension.exists());
    assert_eq!(fs::read_to_string(&agents).unwrap(), EDITED);
}

#[test]
fn a_file_that_cannot_be_changed_fails_its_harness_alone_and_says_why() {
    let tmp = Scratch::new("setup-broken");
    let place = place(tmp.path(), "one");
    let settings = place.roots().claude.join("settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, "[1]").unwrap();
    let done = install(&place.site(), &ALL, true, None).unwrap();
    let claude = &done.harnesses[0];
    assert_eq!(
        (claude.state, claude.action, claude.outcome, claude.note.as_deref()),
        (
            SetupState::Failed,
            Some(SetupAction::Install),
            Some(SetupOutcome::Failed),
            Some("settings.json is not a JSON object")
        )
    );
    assert_eq!(fs::read_to_string(&settings).unwrap(), "[1]");
    assert!(
        done.harnesses[1..].iter().all(|row| row.state == SetupState::Installed),
        "{done:?}"
    );
    assert_eq!(status(&place.site(), &ALL, true).harnesses[0].note, claude.note);
    // Once the user repaired it, the next start completes what they agreed to.
    fs::write(&settings, "{}").unwrap();
    start(&place, &ALL);
    assert_eq!(
        state_of(&status(&place.site(), &ALL, true), Harness::Claude),
        SetupState::Installed
    );
}

/// A record that cannot be saved stops the request before any other file changes.
#[test]
fn nothing_is_written_when_the_choice_cannot_be_saved() {
    let tmp = Scratch::new("setup-unsaved");
    let mut place = place(tmp.path(), "one");
    place.state = tmp.path().join("one/blocked");
    fs::write(&place.state, "a file").unwrap();
    let before = files(tmp.path());
    let refused = install(&place.site(), &ALL, true, None).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Internal, "{refused:?}");
    assert_eq!(files(tmp.path()), before);
}

#[test]
fn without_hooks_the_setup_is_the_skill() {
    let tmp = Scratch::new("setup-off");
    let place = place(tmp.path(), "one");
    let done = install(&place.site(), &ALL, false, None).unwrap();
    assert!(done.hooks_off);
    assert!(
        done.harnesses.iter().all(|row| row.state == SetupState::Installed),
        "{done:?}"
    );
    let hooks = |place: &Place| files(&place.instance.join("providers")).len();
    assert_eq!(hooks(&place), 0);
    // Turned on, what is set up gets its hooks; turned off, all of them go and the skill stays.
    start(&place, &ALL);
    assert!(
        status(&place.site(), &ALL, true)
            .harnesses
            .iter()
            .all(|row| row.state == SetupState::Installed)
    );
    follow(&place, || place.site(), || ALL.to_vec(), false);
    let off = status(&place.site(), &ALL, false);
    assert!(
        off.harnesses.iter().all(|row| row.state == SetupState::Installed),
        "{off:?}"
    );
    let left = files(&place.instance.join("providers"));
    assert!(
        left.iter().all(|(_, text)| !text.contains("report-session")),
        "{left:?}"
    );
    assert!(place.site().skills.claude.join("SKILL.md").is_file());
}

/// `dir`, which is there, by another name: through a symlink, or on Windows in other letter case.
fn other_name(dir: &Path) -> PathBuf {
    #[cfg(unix)]
    {
        let link = dir.with_extension("link");
        std::os::unix::fs::symlink(dir, &link).unwrap();
        link
    }
    #[cfg(not(unix))]
    PathBuf::from(dir.to_string_lossy().to_uppercase())
}

/// Two instances in one home (`hooks/owners.rs`): one's Remove leaves the hook the other keeps, also when that one was
/// told of the folder by another name, and stays removed.
#[test]
fn a_remove_leaves_the_hook_another_instance_keeps() {
    let tmp = Scratch::new("setup-two");
    let (first, second) = (place(tmp.path(), "aaaaaaaa"), place(tmp.path(), "bbbbbbbb"));
    let shared = tmp.path().join("shared");
    fs::create_dir_all(&shared).unwrap();
    let at_home = |home: &Path| crate::agent::hooks::roots(Some(home), Path::new("/nowhere"), &|_| None);
    let (roots, other_roots) = (at_home(&shared), at_home(&other_name(&shared)));
    let roots_of = |place: &Place| {
        if place.instance8 == "aaaaaaaa" {
            roots.clone()
        } else {
            other_roots.clone()
        }
    };
    let at = |place| Site {
        place,
        roots: roots_of(place),
        real: Some(RealHome {
            registry: tmp.path().join("registry"),
            defaults: roots_of(place),
        }),
        skills: Place::site(place).skills,
    };
    let found = [Harness::Claude, Harness::Codex];
    install(&at(&first), &found, true, None).unwrap();
    install(&at(&second), &found, true, None).unwrap();
    let settings = roots.claude.join("settings.json");
    let hooked = || fs::read_to_string(&settings).unwrap().contains("report-session claude");

    let removed = remove(&at(&first), &found, true, Harness::Claude).unwrap();
    assert!(hooked());
    let row = &removed.harnesses[0];
    assert_eq!(
        (row.state, row.action),
        (SetupState::NotInstalled, Some(SetupAction::Install))
    );
    assert!(
        row.note
            .as_deref()
            .is_some_and(|note| note.contains("Another zookeepr")),
        "{row:?}"
    );
    assert_eq!(state_of(&removed, Harness::Codex), SetupState::Installed);
    follow(&first, || at(&first), || found.to_vec(), true);
    assert_eq!(told(&status(&at(&first), &found, true)), told(&removed));
    assert_eq!(
        state_of(&status(&at(&second), &found, true), Harness::Claude),
        SetupState::Installed
    );

    // The last one that kept it takes it out; the first one's restart brings nothing back.
    remove(&at(&second), &found, true, Harness::Claude).unwrap();
    follow(&first, || at(&first), || found.to_vec(), true);
    assert!(!hooked());
}

/// The skill verbs move the skill alone, and a start keeps to what they said.
#[test]
fn a_skill_removed_by_the_cli_stays_removed() {
    let tmp = Scratch::new("setup-cli");
    let place = place(tmp.path(), "one");
    install(&place.site(), &ALL, true, None).unwrap();
    skill_op(&place.site(), SkillOp::Remove(Some(SkillTarget::Claude))).unwrap();
    start(&place, &ALL);
    let now = status(&place.site(), &ALL, true);
    let claude = &now.harnesses[0];
    assert_eq!(
        (claude.state, claude.action),
        (SetupState::UpdateAvailable, Some(SetupAction::Update))
    );
    assert!(!offers(&now));
    // One installed for a harness that is not here follows the build too, but is not made again.
    skill_op(&place.site(), SkillOp::Install(Some(SkillTarget::Claude))).unwrap();
    let file = place.site().skills.claude.join("SKILL.md");
    fs::write(&file, seal("<!-- zookeepr:managed v1 -->\nold\n")).unwrap();
    start(&place, &[Harness::Codex]);
    assert_eq!(fs::read_to_string(&file).unwrap(), stub());
    fs::remove_file(&file).unwrap();
    start(&place, &[Harness::Codex]);
    assert!(!file.exists());
}

/// A record of a newer build: told from the files, never offered, changed or written over.
#[test]
fn a_newer_builds_record_is_left_alone() {
    let tmp = Scratch::new("setup-newer");
    let place = place(tmp.path(), "one");
    let newer = r#"{"version":2,"harnesses":{"claude":"later"}}"#;
    fs::write(place.file(), newer).unwrap();
    let before = files(tmp.path());
    let told = status(&place.site(), &ALL, true);
    assert!(!offers(&told) && told.answered);
    assert_eq!(state_of(&told, Harness::Claude), SetupState::NotInstalled);
    for refused in [
        install(&place.site(), &ALL, true, None),
        remove(&place.site(), &ALL, true, Harness::Claude),
        answer(&place.site(), &ALL, true, Answer::NotNow),
    ] {
        assert_eq!(refused.unwrap_err().code, ErrorCode::Conflict);
    }
    start(&place, &ALL);
    assert_eq!(
        remove_all(&place.site()),
        ("no session hooks to remove\n".to_owned(), 0)
    );
    assert_eq!(files(tmp.path()), before);
}

/// The uninstall takes both parts of every harness, leaves an edited skill, and forgets the agreement: a later install
/// that finds this state asks again and brings nothing back by itself.
#[test]
fn the_uninstall_takes_the_whole_setup() {
    let tmp = Scratch::new("setup-uninstall");
    let place = place(tmp.path(), "one");
    // Two choices, so the first one is in the record's backup.
    install(&place.site(), &ALL, true, Some(&[Harness::Claude])).unwrap();
    install(&place.site(), &ALL, true, None).unwrap();
    assert!(store::bak_path(&place.file()).is_file());
    let skills = place.site().skills;
    fs::write(skills.agents.join("SKILL.md"), EDITED).unwrap();
    let (text, code) = remove_all(&place.site());
    assert_eq!(code, 0, "{text}");
    assert_eq!(text.matches("session hook from").count(), 5, "{text}");
    assert!(text.contains(&format!(
        "removed the zookeepr skill {}",
        skills.claude.join("SKILL.md").display()
    )));
    assert!(text.contains(&format!(
        "left the zookeepr skill {}",
        skills.agents.join("SKILL.md").display()
    )));
    assert!(!skills.claude.exists() && skills.agents.join("SKILL.md").is_file());
    let before = files(tmp.path());
    start(&place, &ALL);
    assert_eq!(files(tmp.path()), before);
    let again = status(&place.site(), &ALL, true);
    assert!(offers(&again) && !again.answered);
}

/// An agreement that stays on disk would bring everything back: the uninstall says so and fails.
#[test]
fn an_agreement_that_cannot_be_forgotten_is_told() {
    let tmp = Scratch::new("setup-unforgotten");
    let place = place(tmp.path(), "one");
    install(&place.site(), &ALL, true, None).unwrap();
    let bak = store::bak_path(&place.file());
    fs::create_dir_all(bak.join("in the way")).unwrap();
    let (text, code) = remove_all(&place.site());
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!("could not forget which agents were set up: {}", bak.display())),
        "{text}"
    );
    assert!(!place.site().skills.claude.exists());
}

/// Codex and Pi read one skill: it stays for a Pi that is off the `PATH` for a while, which then is set up again.
#[test]
fn the_shared_skill_stays_for_a_harness_that_is_away() {
    let tmp = Scratch::new("setup-away");
    let place = place(tmp.path(), "one");
    let both = [Harness::Codex, Harness::Pi];
    install(&place.site(), &both, true, None).unwrap();
    remove(&place.site(), &[Harness::Codex], true, Harness::Codex).unwrap();
    start(&place, &both);
    let back = status(&place.site(), &both, true);
    assert_eq!(state_of(&back, Harness::Codex), SetupState::NotInstalled);
    assert_eq!(state_of(&back, Harness::Pi), SetupState::Installed);
}

/// Each start may be told of another `CLAUDE_CONFIG_DIR`: a removal takes the skill out of every one it was put into.
#[test]
fn a_removal_finds_the_skills_of_earlier_claude_folders() {
    let tmp = Scratch::new("setup-claude-dirs");
    let place = Place {
        isolated: None,
        own_skills: None,
        ..place(tmp.path(), "one")
    };
    let home = &place.home;
    let at = |dir: &str| {
        let var = tmp.path().join(dir).to_string_lossy().into_owned();
        let roots = crate::agent::hooks::roots(None, home, &move |name| {
            (name == "CLAUDE_CONFIG_DIR").then(|| var.clone())
        });
        Site {
            place: &place,
            skills: skill_roots(&roots, home),
            roots,
            real: Some(RealHome {
                registry: tmp.path().join("registry"),
                defaults: crate::agent::hooks::roots(None, home, &|_| None),
            }),
        }
    };
    let found = [Harness::Claude];
    let skill = |dir: &str| at(dir).skills.claude.join("SKILL.md");
    let set_up = || {
        install(&at("first"), &found, true, None).unwrap();
        follow(&place, || at("second"), || found.to_vec(), true);
        follow(&place, || at("third"), || found.to_vec(), true);
        assert!(["first", "second", "third"].iter().all(|dir| skill(dir).is_file()));
    };
    set_up();
    remove(&at("third"), &found, true, Harness::Claude).unwrap();
    assert!(!["first", "second", "third"].iter().any(|dir| skill(dir).exists()));

    // The uninstall names each, and leaves the one the user edited.
    set_up();
    fs::write(skill("second"), EDITED).unwrap();
    let (text, code) = remove_all(&at("fourth"));
    assert_eq!(code, 0, "{text}");
    for (dir, what) in [("first", "removed"), ("second", "left"), ("third", "removed")] {
        let line = format!("{what} the zookeepr skill {}", skill(dir).display());
        assert_eq!(text.matches(&line).count(), 1, "{line}: {text}");
        assert_eq!(skill(dir).exists(), dir == "second");
    }
}

/// A normal instance's `setup.json`, copied into an instance of its own home, names the user's real Claude folder:
/// neither a removal nor the uninstall touches the skill there.
#[test]
fn a_copied_record_leads_no_removal_out_of_an_own_home() {
    let tmp = Scratch::new("setup-copied-record");
    let own = place(tmp.path(), "own");
    let real = SkillRoots {
        claude: tmp.path().join("user/.claude/skills/zookeepr"),
        agents: tmp.path().join("user/.agents/skills/zookeepr"),
    };
    skill::run(SkillOp::Install(None), &real).unwrap();
    let before = files(&tmp.path().join("user"));
    assert_eq!(before.len(), 2);
    let found = [Harness::Claude];
    let set_up = || {
        install(&own.site(), &found, true, None).unwrap();
        own.change(|record| record.claude_skill_in(&real.claude)).unwrap();
        assert!(own.site().skills.claude.exists());
    };
    set_up();
    remove(&own.site(), &found, true, Harness::Claude).unwrap();
    assert!(!own.site().skills.claude.exists());
    assert_eq!(files(&tmp.path().join("user")), before);
    set_up();
    remove_all(&own.site());
    assert!(!own.site().skills.claude.exists());
    assert_eq!(files(&tmp.path().join("user")), before);
}

/// A setup an earlier build completed has no record. Once the user agreed to "Install all" it follows the running
/// build like any other, an edited skill aside.
#[test]
fn a_complete_setup_without_a_record_follows_the_build_once_agreed() {
    let tmp = Scratch::new("setup-complete");
    let place = place(tmp.path(), "one");
    install(&place.site(), &ALL, true, None).unwrap();
    fs::remove_file(place.file()).unwrap();
    let site = place.site();
    let extension = site.roots.pi.join(ext::FILE);
    let (claude, agents) = (site.skills.claude.join("SKILL.md"), site.skills.agents.join("SKILL.md"));
    fs::write(&agents, EDITED).unwrap();
    let written = files(tmp.path());

    let done = install(&place.site(), &ALL, true, None).unwrap();
    assert_eq!(state_of(&done, Harness::Claude), SetupState::Installed);
    assert_eq!(state_of(&done, Harness::Pi), SetupState::Modified);
    let mut now = files(tmp.path());
    now.retain(|(path, _)| !path.starts_with(&place.state));
    assert_eq!(now, written, "all of it was there already");

    fs::write(
        &extension,
        "// installed by zookeepr\n// ZOOKEEPR_INTEGRATION=pi\n// old\n",
    )
    .unwrap();
    fs::write(&claude, seal("<!-- zookeepr:managed v1 -->\nold\n")).unwrap();
    start(&place, &ALL);
    assert_eq!(fs::read_to_string(&extension).unwrap(), ext::text(Harness::Pi));
    assert_eq!(fs::read_to_string(&claude).unwrap(), stub());
    assert_eq!(fs::read_to_string(&agents).unwrap(), EDITED);
}

#[test]
fn a_harness_that_is_not_here_is_refused() {
    let tmp = Scratch::new("setup-absent");
    let place = place(tmp.path(), "one");
    let refused = install(&place.site(), &[Harness::Pi], true, Some(&[Harness::Codex])).unwrap_err();
    assert_eq!(refused.code, ErrorCode::HarnessNotFound);
    assert!(refused.message.contains("Codex"), "{refused:?}");
    assert_eq!(files(tmp.path()), []);
}
