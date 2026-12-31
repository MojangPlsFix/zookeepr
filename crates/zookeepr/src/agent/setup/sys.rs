//! IO of the agents' setup ([`super`]): the record `setup.json` in the state dir, and the harness and skill files of
//! one instance, through [`crate::agent::hooks::sys`] and [`crate::skill::sys`]. The daemon runs these on one thread
//! (`ipc/server/setup.rs`), so no two of them overlap. A record a newer build wrote is left alone and changes nothing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io, iter};

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::layout::{Layout, SkillRoots};
use zookeepr_proto::setup::{Answer, SetupStatus};
use zookeepr_proto::skill::{SkillState, SkillStatus, SkillTarget};
use zookeepr_proto::variables::Named;

use super::{FILE, Facts, HookPart, Left, Record, SCHEMA};
use crate::agent::harness::{self, Harness, Mark};
use crate::agent::hooks::sys::{self as hooks, Done, RealHome, Synced};
use crate::agent::hooks::{Roots, removal_report};
use crate::env::Probe;
use crate::skill::{Op as SkillOp, sys as skill};
use crate::store;
use crate::term::spawn::Os;

/// Where an instance's setup goes and where it keeps its record.
#[derive(Clone)]
pub struct Place {
    /// The isolated `ZOOKEEPR_HOME` when the instance may not touch the real home.
    isolated: Option<PathBuf>,
    /// The user's home.
    home: PathBuf,
    state: PathBuf,
    /// The instance's identity: its `ZOOKEEPR_HOME`, else its state dir, and the hash8 of that.
    instance: PathBuf,
    instance8: String,
    /// The skill roots of an instance with a `ZOOKEEPR_HOME`: its own.
    own_skills: Option<SkillRoots>,
    probe: Option<Arc<Probe>>,
}

/// [`Place`] with the folders the user's login environment names.
pub struct Site<'a> {
    place: &'a Place,
    roots: Roots,
    /// `None` for an isolated instance; the real harness folders are shared with every other instance there.
    real: Option<RealHome>,
    skills: SkillRoots,
}

impl Place {
    /// The place of the instance `layout` for the user whose home is `home`; `probe` knows their login environment.
    pub fn new(layout: Layout, home: PathBuf, probe: Option<Arc<Probe>>) -> Place {
        Place {
            isolated: layout.home.clone().filter(|_| !layout.real_home),
            home,
            instance: layout.home.clone().unwrap_or_else(|| layout.state.clone()),
            own_skills: layout.home.is_some().then_some(layout.skills),
            state: layout.state,
            instance8: layout.instance8,
            probe,
        }
    }

    /// The harness config dirs of the user's login environment, where the setup goes; it may wait for that, which an
    /// isolated instance's do not depend on.
    pub fn roots(&self) -> Roots {
        hooks::login_roots(self.isolated.as_deref(), &self.home, self.probe.as_deref())
    }

    /// Those that an agent in `cwd` has in a terminal with `folders` of the user's own variables; it may wait as
    /// [`Place::roots`] does.
    pub fn terminal_roots(&self, folders: &Named, cwd: &Path) -> Roots {
        hooks::terminal_roots(
            self.isolated.as_deref(),
            &self.home,
            self.probe.as_deref(),
            (folders, cwd),
        )
    }

    /// Where its files are; it waits as [`Place::roots`] does.
    pub fn site(&self) -> Site<'_> {
        let roots = self.roots();
        let skills = self
            .own_skills
            .clone()
            .unwrap_or_else(|| skill_roots(&roots, &self.home));
        let shared = self.isolated.is_none();
        Site {
            place: self,
            real: shared.then(|| hooks::real_home(&self.home, self.probe.as_deref())),
            roots,
            skills,
        }
    }

    fn file(&self) -> PathBuf {
        self.state.join(FILE)
    }

    /// What the user chose; the empty record when nothing was chosen yet.
    fn record(&self) -> Result<Record, ErrorBody> {
        let file = self.file();
        match store::load::<Record>(&store::Env::system(), &file, &SCHEMA) {
            Ok(loaded) => Ok(loaded.value.unwrap_or_default()),
            Err(err @ store::LoadError::TooNew { .. }) => {
                tracing::warn!(%err, "the agents' setup is left as it is");
                Err(ErrorBody::new(
                    ErrorCode::Conflict,
                    "a newer zookeepr set up the agents here; update this one to change it",
                ))
            }
            Err(err) => Err(ErrorBody::new(ErrorCode::Internal, err.to_string())),
        }
    }

    /// Changes the record; nothing else is written when that fails.
    fn change(&self, change: impl FnOnce(&mut Record)) -> Result<Record, ErrorBody> {
        let before = self.record()?;
        let mut record = before.clone();
        change(&mut record);
        if record != before {
            let save = |err: String| {
                ErrorBody::new(ErrorCode::Internal, format!("cannot save what is set up: {err}"))
                    .with_hint(self.file().to_string_lossy())
            };
            let bytes = store::to_bytes(&record).map_err(|err| save(err.to_string()))?;
            store::publish(&store::Env::system(), &self.file(), &bytes).map_err(|err| save(err.to_string()))?;
        }
        Ok(record)
    }

    /// Forgets what the user chose; a newer build's record stays. The copy of its last version goes first: the next
    /// start would read that one in its place.
    fn forget(&self) -> Result<(), String> {
        if self.record().is_err_and(|err| err.code == ErrorCode::Conflict) {
            return Ok(());
        }
        let file = self.file();
        for path in [store::bak_path(&file), file] {
            match fs::remove_file(&path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(format!("{}: {err}", path.display())),
                _ => {}
            }
        }
        Ok(())
    }
}

/// The skill roots beside the harness config dirs `roots` of the user whose home is `home`: Claude Code's where its
/// login environment puts it.
fn skill_roots(roots: &Roots, home: &Path) -> SkillRoots {
    let at = |dir: &Path| dir.join("skills").join("zookeepr");
    SkillRoots {
        claude: at(&roots.claude),
        agents: at(&home.join(".agents")),
    }
}

/// `op` on one of the skill roots `roots`: why it failed, if it did. A file the user edited is no failure: its row says
/// so.
fn skill_op_in(op: SkillOp, roots: &SkillRoots) -> Option<String> {
    match skill::run(op, roots) {
        Err(err) if err.code != ErrorCode::Conflict => Some(err.message),
        _ => None,
    }
}

/// The failures among `done`, by the harness's key.
fn failures(done: &[Synced]) -> Vec<(&'static str, String)> {
    done.iter()
        .filter_map(|(harness, _, done)| match done {
            Done::Failed(why) => Some((harness.key, why.clone())),
            _ => None,
        })
        .collect()
}

/// Every harness a removal looks for.
fn every() -> Vec<Mark> {
    harness::marks().collect()
}

impl Site<'_> {
    fn id(&self) -> (&Path, &str) {
        (&self.place.instance, &self.place.instance8)
    }

    fn install_hooks(&self, harnesses: &[Harness]) -> Vec<Synced> {
        let marks: Vec<Mark> = harnesses.iter().map(|harness| harness.mark()).collect();
        hooks::install_hooks(&self.roots, self.real.as_ref(), self.id(), Os::HOST, &marks)
    }

    fn remove_hooks(&self, harnesses: &[Mark]) -> Vec<Synced> {
        hooks::remove_hooks(&self.roots, self.real.as_ref(), self.id(), Os::HOST, harnesses)
    }

    /// [`Place::change`]; where Claude Code's skill is kept goes on record too, unless the instance has skill roots of
    /// its own, which no login environment moves.
    fn change(&self, change: impl FnOnce(&mut Record)) -> Result<Record, ErrorBody> {
        self.place.change(|record| {
            change(record);
            if self.place.own_skills.is_none() {
                record.claude_skill_in(&self.skills.claude);
            }
        })
    }

    /// The skill roots a removal looks into: this start's, and those of `record`'s earlier ones. An instance with skill
    /// roots of its own has no earlier ones: such a record came from another instance, whose skills they are.
    fn skill_places(&self, record: &Record) -> Vec<SkillRoots> {
        let known = match self.place.own_skills {
            Some(_) => &[][..],
            None => &record.claude_skills,
        };
        let earlier = known.iter().filter(|dir| **dir != self.skills.claude);
        let earlier = earlier.map(|claude| SkillRoots {
            claude: claude.clone(),
            agents: self.skills.agents.clone(),
        });
        iter::once(self.skills.clone()).chain(earlier).collect()
    }

    /// The config dirs another live instance keeps its hooks in.
    fn kept(&self) -> Vec<PathBuf> {
        let real = self.real.as_ref();
        real.map(|real| hooks::kept_elsewhere(&self.roots, real, &self.place.instance8))
            .unwrap_or_default()
    }

    /// The harnesses of `found` as they are on disk.
    fn facts(&self, found: &[Harness], hooks_on: bool) -> Vec<Facts> {
        let kept = self.kept();
        let skills = skill::run(SkillOp::Status, &self.skills).map_or_else(|_| Vec::new(), |status| status.targets);
        found
            .iter()
            .map(|&harness| {
                let hook = hooks::inspect(&self.roots, Os::HOST, &harness.mark()).filter(|_| hooks_on);
                let skill = skills.iter().find(|row| row.target == harness.spec().skill);
                let mut paths = Vec::new();
                paths.extend(hook.as_ref().map(|(_, file)| file.to_string_lossy().into_owned()));
                paths.extend(skill.map(|row| row.path.clone()));
                Facts {
                    harness,
                    kept: hook
                        .as_ref()
                        .and_then(|(_, file)| file.parent())
                        .is_some_and(|at| kept.iter().any(|dir| hooks::same_dir(dir, at))),
                    hook: hook.map_or(HookPart::Off, |(part, _)| part),
                    skill: skill.map_or(SkillState::NotInstalled, |row| row.state),
                    paths,
                }
            })
            .collect()
    }

    /// The harnesses zookeepr no longer supports as they are on disk, beside `all`, the ones found.
    fn left(&self, record: &Record, all: &[Facts]) -> Vec<Left> {
        let retired: Vec<Mark> = harness::retired().collect();
        if retired.is_empty() {
            return Vec::new();
        }
        let kept = self.kept();
        let skills = skill::run(SkillOp::Status, &self.skills).unwrap_or_default().targets;
        let there = |target| {
            let mut rows = skills.iter();
            rows.any(|row| row.target == target && row.state != SkillState::NotInstalled)
        };
        let left = |harness: Mark| {
            let dir = harness.hook.and_then(|(_, dir)| dir(&self.roots));
            Left {
                hook: hooks::held(&self.roots, &harness),
                kept: dir.is_some_and(|at| kept.iter().any(|dir| hooks::same_dir(dir, at))),
                skill: there(harness.skill) && !super::skill_shared(record, all, &harness),
                harness,
            }
        };
        retired.into_iter().map(left).collect()
    }

    /// The answer to every `setup.*` request: the rows of the harnesses `found`, and of those zookeepr no longer supports.
    fn reply(&self, record: &Record, found: &[Harness], on: bool, failed: &[(&'static str, String)]) -> SetupStatus {
        let all = self.facts(found, on);
        let mut rows = super::rows(record, &all, failed);
        rows.extend(super::left_rows(record, &self.left(record, &all), failed));
        SetupStatus {
            answered: record.answer.is_some(),
            hooks_off: !on,
            harnesses: rows,
        }
    }
}

/// `setup.status`: the harnesses `found` in the environment, `hooks_on` being `[resume] harness_hooks`. Beside a
/// record of a newer build the files are still told, and nothing is offered.
pub fn status(site: &Site<'_>, found: &[Harness], hooks_on: bool) -> SetupStatus {
    let known = site.place.record();
    let newer = known.is_err();
    let record = known.unwrap_or_default();
    let mut status = site.reply(&record, found, hooks_on, &[]);
    if newer {
        status.answered = true;
        status.harnesses.iter_mut().for_each(|row| row.offer = false);
    }
    status
}

/// `setup.install`: `only`, or every one of `found` without a complete setup. What the user chose is on record before
/// the first file changes, so a start after a crash finishes it.
pub fn install(
    site: &Site<'_>,
    found: &[Harness],
    hooks_on: bool,
    only: Option<&[Harness]>,
) -> Result<SetupStatus, ErrorBody> {
    let mut asked = only.unwrap_or_default().iter();
    if let Some(only) = asked.find(|only| !found.contains(only)) {
        return Err(ErrorBody::new(
            ErrorCode::HarnessNotFound,
            format!("{} is not installed here", only.name()),
        ));
    }
    let before = super::rows(&site.place.record()?, &site.facts(found, hooks_on), &[]);
    let chosen = super::to_install(&before, only);
    let record = site.change(|record| record.install(&super::to_record(&before, only), found))?;
    let mut failed = if hooks_on {
        failures(&site.install_hooks(&chosen))
    } else {
        Vec::new()
    };
    for target in SkillTarget::ALL {
        let readers: Vec<Harness> = chosen
            .iter()
            .copied()
            .filter(|harness| harness.spec().skill == target)
            .collect();
        if !readers.is_empty()
            && let Some(why) = skill_op_in(SkillOp::Install(Some(target)), &site.skills)
        {
            failed.extend(readers.into_iter().map(|harness| (harness.key(), why.clone())));
        }
    }
    let mut status = site.reply(&record, found, hooks_on, &failed);
    status.harnesses = super::with_outcomes(status.harnesses, &before, only);
    Ok(status)
}

/// `setup.remove`: `harness`'s hook, and its skill unless another harness that is set up reads the same root. Also of one
/// that zookeepr no longer supports.
pub fn remove(site: &Site<'_>, found: &[Harness], hooks_on: bool, harness: &Mark) -> Result<SetupStatus, ErrorBody> {
    let shared = super::skill_shared(&site.place.record()?, &site.facts(found, hooks_on), harness);
    let record = site.change(|record| record.remove(harness, !shared))?;
    let mut failed = failures(&site.remove_hooks(&[*harness]));
    if !shared {
        let op = SkillOp::Remove(Some(harness.skill));
        let places = site.skill_places(&record);
        failed.extend(
            places
                .iter()
                .filter_map(|roots| Some((harness.key, skill_op_in(op, roots)?))),
        );
    }
    Ok(site.reply(&record, found, hooks_on, &failed))
}

/// `setup.answer`: nothing but the record changes.
pub fn answer(site: &Site<'_>, found: &[Harness], hooks_on: bool, answer: Answer) -> Result<SetupStatus, ErrorBody> {
    let record = site.place.change(|record| record.answer(answer, found))?;
    Ok(site.reply(&record, found, hooks_on, &[]))
}

/// `skill.status`, `skill.install` and `skill.remove`: the skill files alone. A removed one stays removed at the next
/// start, an installed one follows the running build.
pub fn skill_op(site: &Site<'_>, op: SkillOp) -> Result<SkillStatus, ErrorBody> {
    if op != SkillOp::Status {
        site.change(|record| record.skill(op))?;
    }
    skill::run(op, &site.skills)
}

/// The start of a core, and a change of `[resume] harness_hooks`: what is set up is brought to the running build;
/// with the hooks off every one of ours goes, whoever set it up, and with them on those of harnesses zookeepr no longer
/// supports. `site` and `found` may wait for the login shell, so they are asked only when there is something to do.
pub fn follow<'a>(
    place: &'a Place,
    site: impl FnOnce() -> Site<'a>,
    found: impl FnOnce() -> Vec<Harness>,
    hooks_on: bool,
) {
    let record = place.record().unwrap_or_default();
    if hooks_on && !record.follows() {
        tracing::info!(on = true, "agent setup synced: nothing is set up");
        return;
    }
    let site = site();
    if !hooks_on {
        let done = site.remove_hooks(&every());
        tracing::info!(on = false, ?done, "agent setup synced");
        if !record.follows() {
            return;
        }
    }
    let found = found();
    if hooks_on {
        let retired = record.retired();
        if !retired.is_empty() {
            let done = site.remove_hooks(&retired);
            tracing::info!(?done, "hooks of harnesses that are no longer supported");
        }
        let done = site.install_hooks(&record.hooks(&found));
        tracing::info!(on = true, ?done, "agent setup synced");
    }
    if let Err(err) = site.change(|_| {}) {
        tracing::warn!(why = %err.message, "skills not updated");
        return;
    }
    for target in record.skill_roots() {
        // A root none of the harnesses here reads gets no new file, but one it has stays current.
        let read = found.iter().any(|harness| harness.spec().skill == target);
        let there = || {
            let status = skill::run(SkillOp::Status, &site.skills);
            status.is_ok_and(|status| {
                let mut rows = status.targets.iter();
                rows.any(|row| row.target == target && row.state != SkillState::NotInstalled)
            })
        };
        if (read || there())
            && let Some(why) = skill_op_in(SkillOp::Install(Some(target)), &site.skills)
        {
            tracing::warn!(?target, "skill not updated: {why}");
        }
    }
}

/// Runs `zookeepr agent hooks remove` ([`crate::agent::hooks::REMOVE_ARGV`]): takes the whole setup of the current
/// instance out (every session hook, and every skill the user did not edit), forgets what they chose, prints what it
/// changed, could not change or left, and where, and returns the exit code of [`removal_report`]. The uninstall stops
/// the cores first.
pub fn remove_now() -> i32 {
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => {
            eprintln!("zookeepr agent hooks remove: {err}");
            return 1;
        }
    };
    let isolated = layout.home.clone().filter(|_| !layout.real_home);
    // The daemon's own choice of home (`daemon_info`).
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    let Some(home) = home.or_else(|| isolated.clone()) else {
        eprintln!("zookeepr agent hooks remove: neither HOME nor USERPROFILE is an absolute path");
        return 1;
    };
    // An isolated instance's dirs do not depend on the login environment.
    let probe = isolated.is_none().then(|| Arc::new(Probe::detect()));
    let place = Place::new(layout, home, probe);
    let (text, code) = remove_all(&place.site());
    print!("{text}");
    code
}

/// [`remove_now`] at `site`: what it says and its exit code.
fn remove_all(site: &Site<'_>) -> (String, i32) {
    let place = site.place;
    let done = site.remove_hooks(&every());
    let mut skills = site.skill_places(&place.record().unwrap_or_default());
    // Alpha 2 kept no record of where it put the skill: the default folder is looked at too.
    if let Some(real) = site.real.as_ref().filter(|_| place.own_skills.is_none()) {
        skills.push(skill_roots(&real.defaults, &place.home));
    }
    let mut files: Vec<(PathBuf, Done)> = Vec::new();
    for roots in &skills {
        let before = skill::run(SkillOp::Status, roots).unwrap_or_default();
        for row in before.targets {
            let path = PathBuf::from(&row.path);
            if files.iter().any(|(seen, _)| *seen == path) {
                continue;
            }
            let done = match (row.state, skill::run(SkillOp::Remove(Some(row.target)), roots)) {
                (SkillState::NotInstalled, _) => Done::Absent,
                (_, Ok(_)) => Done::Removed,
                (_, Err(err)) if err.code == ErrorCode::Conflict => Done::Kept,
                (_, Err(err)) => Done::Failed(err.message),
            };
            files.push((path, done));
        }
    }
    let (mut text, mut code) = removal_report(&done, &files);
    // Nothing comes back by itself, and an install that finds this state dir again asks again.
    if let Err(why) = place.forget() {
        text.push_str(&format!("could not forget which agents were set up: {why}\n"));
        code = 1;
    }
    (text, code)
}

#[cfg(test)]
#[path = "sys_tests.rs"]
mod tests;
