//! The setup on real directories: one instance with its own harness and skill folders, and two that share a home.

use std::fs;
use std::sync::LazyLock;

use zookeepr_proto::setup::{SetupAction, SetupOutcome, SetupRow, SetupState};

use super::*;
use crate::agent::harness::Hook;
use crate::agent::hooks::ext;
use crate::agent::scratch::Scratch;
use crate::skill::{seal, stub};

static ALL: LazyLock<Vec<Harness>> = LazyLock::new(|| harness::supported().collect());
const EDITED: &str = "# my own skill\n";

/// The harness with a skill root of its own, and three that share theirs: whichever the table has.
fn alone() -> Harness {
    reader(SkillTarget::Claude, 0)
}
fn one() -> Harness {
    reader(SkillTarget::Agents, 0)
}
fn two() -> Harness {
    reader(SkillTarget::Agents, 1)
}
fn reader(skill: SkillTarget, n: usize) -> Harness {
    let mut readers = harness::supported().filter(|harness| harness.spec().skill == skill);
    readers.nth(n).expect("a harness that reads it")
}

/// A harness whose hook is a file of ours, and that file.
fn with_extension(site: &Site<'_>) -> (Harness, PathBuf) {
    let found = harness::supported().find(|harness| matches!(harness.spec().hook, Some((Hook::Extension, _))));
    let harness = found.expect("a harness with an extension");
    let (_, file) = hooks::inspect(&site.roots, Os::HOST, &harness.mark()).expect("its file");
    (harness, file)
}

/// The text an earlier build put there.
fn earlier(harness: Harness) -> String {
    format!(
        "// installed by zookeepr\n// ZOOKEEPR_INTEGRATION={}\n// old\n",
        harness.key()
    )
}

fn remove(site: &Site<'_>, found: &[Harness], on: bool, harness: Harness) -> Result<SetupStatus, ErrorBody> {
    super::remove(site, found, on, &harness.mark())
}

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
    let two = status(&place.site(), &[one(), two()], true);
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

    let after = removed(one());
    assert_eq!(state_of(&after, one()), SetupState::NotInstalled);
    assert_eq!(state_of(&after, two()), SetupState::Installed);
    assert!(skill.is_file() && !offers(&after));
    start(&place, &ALL);
    let restarted = status(&place.site(), &ALL, true);
    assert_eq!(told(&restarted), told(&after));

    let mut last = after;
    for harness in ALL
        .iter()
        .filter(|harness| harness.spec().skill == SkillTarget::Agents)
        .skip(1)
    {
        assert!(skill.is_file(), "{harness:?} still reads it");
        last = removed(*harness);
    }
    assert!(!skill.exists(), "the last of them takes the skill");
    start(&place, &ALL);
    assert!(!skill.exists());
    assert_eq!(told(&status(&place.site(), &ALL, true)), told(&last));
    assert_eq!(state_of(&last, alone()), SetupState::Installed);
}

/// What alpha 2 left: every hook, no skill, no record.
#[test]
fn an_earlier_builds_hooks_stay_as_they_are_until_the_user_answers() {
    let tmp = Scratch::new("setup-alpha2");
    let place = place(tmp.path(), "one");
    place.site().install_hooks(&ALL);
    let (extended, file) = with_extension(&place.site());
    let old = ext::text(&extended.mark());
    let old = old.replace("ZOOKEEPR_INTEGRATION_VERSION=1", "ZOOKEEPR_INTEGRATION_VERSION=0");
    fs::write(file, &old).unwrap();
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
    let (extended, extension) = with_extension(&site);
    let age = || {
        fs::write(&extension, earlier(extended)).unwrap();
        fs::write(
            &claude,
            seal("---\nname: zookeepr\n---\n<!-- zookeepr:managed v1 -->\nold\n"),
        )
        .unwrap();
        fs::write(&agents, EDITED).unwrap();
    };
    age();
    start(&place, &ALL);
    assert_eq!(fs::read_to_string(&extension).unwrap(), ext::text(&extended.mark()));
    assert_eq!(fs::read_to_string(&claude).unwrap(), stub());
    assert_eq!(fs::read_to_string(&agents).unwrap(), EDITED);
    let now = status(&place.site(), &ALL, true);
    assert_eq!(state_of(&now, alone()), SetupState::Installed);
    assert_eq!(state_of(&now, extended), SetupState::Modified);

    // Set up all does the same, and says which ones stay the user's.
    age();
    let done = install(&place.site(), &ALL, true, None).unwrap();
    let outcomes: Vec<_> = done.harnesses.iter().map(|row| row.outcome).collect();
    let modified = Some(SetupOutcome::Modified);
    let edited = |harness: &Harness| harness.spec().skill == SkillTarget::Agents;
    let want = ALL.iter().map(|harness| {
        if edited(harness) {
            modified
        } else {
            Some(SetupOutcome::Done)
        }
    });
    assert_eq!(outcomes, want.collect::<Vec<_>>());
    assert_eq!(fs::read_to_string(&extension).unwrap(), ext::text(&extended.mark()));
    // Remove takes the hooks and leaves the user's file.
    for harness in ALL.iter().filter(|harness| edited(harness)) {
        remove(&place.site(), &ALL, true, *harness).unwrap();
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
        state_of(&status(&place.site(), &ALL, true), alone()),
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
    let found = [alone(), one()];
    install(&at(&first), &found, true, None).unwrap();
    install(&at(&second), &found, true, None).unwrap();
    let settings = roots.claude.join("settings.json");
    let hooked = || fs::read_to_string(&settings).unwrap().contains("report-session claude");

    let removed = remove(&at(&first), &found, true, alone()).unwrap();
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
    assert_eq!(state_of(&removed, one()), SetupState::Installed);
    follow(&first, || at(&first), || found.to_vec(), true);
    assert_eq!(told(&status(&at(&first), &found, true)), told(&removed));
    assert_eq!(
        state_of(&status(&at(&second), &found, true), alone()),
        SetupState::Installed
    );

    // The last one that kept it takes it out; the first one's restart brings nothing back.
    remove(&at(&second), &found, true, alone()).unwrap();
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
    start(&place, &[one()]);
    assert_eq!(fs::read_to_string(&file).unwrap(), stub());
    fs::remove_file(&file).unwrap();
    start(&place, &[one()]);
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
    assert_eq!(state_of(&told, alone()), SetupState::NotInstalled);
    for refused in [
        install(&place.site(), &ALL, true, None),
        remove(&place.site(), &ALL, true, alone()),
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
    install(&place.site(), &ALL, true, Some(&[alone()])).unwrap();
    install(&place.site(), &ALL, true, None).unwrap();
    assert!(store::bak_path(&place.file()).is_file());
    let skills = place.site().skills;
    fs::write(skills.agents.join("SKILL.md"), EDITED).unwrap();
    let (text, code) = remove_all(&place.site());
    assert_eq!(code, 0, "{text}");
    assert_eq!(text.matches("session hook from").count(), ALL.len(), "{text}");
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

/// Two harnesses read one skill: it stays for one that is off the `PATH` for a while, which then is set up again.
#[test]
fn the_shared_skill_stays_for_a_harness_that_is_away() {
    let tmp = Scratch::new("setup-away");
    let place = place(tmp.path(), "one");
    let both = [one(), two()];
    install(&place.site(), &both, true, None).unwrap();
    remove(&place.site(), &[one()], true, one()).unwrap();
    start(&place, &both);
    let back = status(&place.site(), &both, true);
    assert_eq!(state_of(&back, one()), SetupState::NotInstalled);
    assert_eq!(state_of(&back, two()), SetupState::Installed);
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
    let found = [alone()];
    let skill = |dir: &str| at(dir).skills.claude.join("SKILL.md");
    let set_up = || {
        install(&at("first"), &found, true, None).unwrap();
        follow(&place, || at("second"), || found.to_vec(), true);
        follow(&place, || at("third"), || found.to_vec(), true);
        assert!(["first", "second", "third"].iter().all(|dir| skill(dir).is_file()));
    };
    set_up();
    remove(&at("third"), &found, true, alone()).unwrap();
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
    let found = [alone()];
    let set_up = || {
        install(&own.site(), &found, true, None).unwrap();
        own.change(|record| record.claude_skill_in(&real.claude)).unwrap();
        assert!(own.site().skills.claude.exists());
    };
    set_up();
    remove(&own.site(), &found, true, alone()).unwrap();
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
    let (extended, extension) = with_extension(&site);
    let (claude, agents) = (site.skills.claude.join("SKILL.md"), site.skills.agents.join("SKILL.md"));
    fs::write(&agents, EDITED).unwrap();
    let written = files(tmp.path());

    let done = install(&place.site(), &ALL, true, None).unwrap();
    assert_eq!(state_of(&done, alone()), SetupState::Installed);
    assert_eq!(state_of(&done, extended), SetupState::Modified);
    let mut now = files(tmp.path());
    now.retain(|(path, _)| !path.starts_with(&place.state));
    assert_eq!(now, written, "all of it was there already");

    fs::write(&extension, earlier(extended)).unwrap();
    fs::write(&claude, seal("<!-- zookeepr:managed v1 -->\nold\n")).unwrap();
    start(&place, &ALL);
    assert_eq!(fs::read_to_string(&extension).unwrap(), ext::text(&extended.mark()));
    assert_eq!(fs::read_to_string(&claude).unwrap(), stub());
    assert_eq!(fs::read_to_string(&agents).unwrap(), EDITED);
}

#[test]
fn a_harness_that_is_not_here_is_refused() {
    let tmp = Scratch::new("setup-absent");
    let place = place(tmp.path(), "one");
    let refused = install(&place.site(), &[two()], true, Some(&[one()])).unwrap_err();
    assert_eq!(refused.code, ErrorCode::HarnessNotFound);
    assert!(refused.message.contains(one().name()), "{refused:?}");
    assert_eq!(files(tmp.path()), []);
}

/// The hook and the skill of a harness that was set up before zookeepr stopped supporting it, and its hook's file.
fn set_up_before(place: &Place) -> PathBuf {
    let gone = Harness::Test;
    let site = place.site();
    site.install_hooks(&[gone]);
    skill::run(SkillOp::Install(Some(gone.spec().skill)), &site.skills).unwrap();
    site.change(|record| record.install(&[gone], &[gone])).unwrap();
    hooks::held(&site.roots, &gone.mark()).expect("its hook")
}

/// The start takes the hook of a harness that is no longer supported out by itself and says so; what the user chose stays
/// for the release before, and the rest goes with a Remove.
#[test]
fn a_retired_harness_loses_its_hook_at_the_start_and_the_rest_by_a_remove() {
    let tmp = Scratch::new("setup-retired");
    let place = place(tmp.path(), "one");
    let gone = Harness::Test.mark();
    let hook = set_up_before(&place);
    install(&place.site(), &[alone()], true, None).unwrap();
    let chosen = fs::read_to_string(place.file()).unwrap();
    let row = |status: &SetupStatus| status.harnesses.iter().find(|row| row.harness == gone.key).cloned();
    let before = row(&status(&place.site(), &ALL, true)).expect("a row");
    assert_eq!(before.paths, [hook.to_string_lossy()]);

    for _ in 0..2 {
        start(&place, &ALL);
        assert!(!hook.exists());
        assert_eq!(fs::read_to_string(place.file()).unwrap(), chosen);
    }
    let now = status(&place.site(), &ALL, true);
    assert_eq!(state_of(&now, alone()), SetupState::Installed);
    let left = row(&now).expect("a row");
    assert_eq!((left.action, left.offer), (Some(SetupAction::Remove), false));
    let note = "zookeepr no longer supports Test Harness. It took its session hook out; the skill is still there.";
    assert_eq!(left.note.as_deref(), Some(note));
    // A Set up all is none of its business.
    let all = install(&place.site(), &ALL, true, None).unwrap();
    assert_eq!(row(&all).expect("a row").outcome, None);
    for harness in ALL.iter().filter(|harness| harness.spec().skill == gone.skill) {
        remove(&place.site(), &ALL, true, *harness).unwrap();
    }

    let skill = place.site().skills.agents.join("SKILL.md");
    assert!(skill.is_file(), "it is the last one that has it");
    let after = super::remove(&place.site(), &ALL, true, &gone).unwrap();
    assert_eq!(row(&after), None);
    assert!(!skill.exists());
    assert_eq!(state_of(&after, alone()), SetupState::Installed);
}

/// What cannot be taken out is told, and a hook another instance keeps stays.
#[test]
fn a_retired_harness_says_what_is_still_there() {
    let gone = Harness::Test.mark();
    let left = |hook: bool, kept, skill| Left {
        harness: gone,
        hook: hook.then(|| PathBuf::from("/f")),
        kept,
        skill,
    };
    let chosen = Record {
        harnesses: [(gone.key.to_owned(), true)].into(),
        ..Record::default()
    };
    let told = |record: &Record, left, failed: &[(&'static str, String)]| {
        let row = super::super::left_rows(record, &[left], failed).pop()?;
        let note = row.note?;
        Some((
            row.state,
            note.strip_prefix("zookeepr no longer supports Test Harness. ")?
                .to_owned(),
        ))
    };
    let said = |state, rest: &str| Some((state, rest.to_owned()));
    assert_eq!(
        told(&chosen, left(true, false, true), &[]),
        said(SetupState::Installed, "Its session hook is still there.")
    );
    assert_eq!(
        told(&chosen, left(true, true, false), &[]),
        said(
            SetupState::NotInstalled,
            "Another zookeepr on this system still uses it."
        )
    );
    assert_eq!(
        told(&chosen, left(false, false, false), &[]),
        said(SetupState::NotInstalled, "It took its session hook out.")
    );
    // The user chose nothing for it here: a hook of ours is told, one of another instance is not.
    let none = Record::default();
    assert!(told(&none, left(true, false, false), &[]).is_some());
    assert_eq!(told(&none, left(true, true, false), &[]), None);
    assert_eq!(told(&none, left(false, false, true), &[]), None);
    let failed = [(gone.key, "x is read-only".to_owned())];
    assert_eq!(
        told(&none, left(false, false, false), &failed),
        said(SetupState::Failed, "x is read-only")
    );
}

/// The uninstall, and a switch to no hooks, find the hook of a harness that is no longer supported.
#[test]
fn the_uninstall_takes_a_retired_harness_out() {
    let tmp = Scratch::new("setup-retired-uninstall");
    let place = place(tmp.path(), "one");
    let hook = set_up_before(&place);
    follow(&place, || place.site(), || ALL.to_vec(), false);
    assert!(!hook.exists());
    set_up_before(&place);
    let (text, code) = remove_all(&place.site());
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("removed the Test Harness session hook from"), "{text}");
    assert!(!hook.exists() && !place.site().skills.agents.exists());
}
