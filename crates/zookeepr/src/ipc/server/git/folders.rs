//! Folder projects and git (user, 2026-12-27): git is no prerequisite. Without a git that can be used, a directory is added as
//! a folder; it is a git project under the same id once git is there, or once somebody made it a repository. Whether a folder
//! has a `.git` is all that is looked at until then, so git still never runs for a plain folder (D37).

use std::path::{Path, PathBuf};
use std::thread;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{Project, ProjectKind, ProjectView, TermId, WaitsFor};

use super::{Git, Scope, Shared};
use crate::git::find;
use crate::model::{Outcome, Workspace};

/// What a machine lacks on which git was refused with `code`; `None` when git itself is all right.
pub(super) fn lacking(code: ErrorCode) -> Option<WaitsFor> {
    match code {
        ErrorCode::GitMissing => Some(WaitsFor::Git),
        ErrorCode::GitTooOld => Some(WaitsFor::NewerGit),
        _ => None,
    }
}

fn waits(project: &Project) -> bool {
    project.kind == ProjectKind::Folder && project.waits_for.is_some()
}

/// The roots of the folder projects `pick` finds that wait for a repository or for git.
fn roots(shared: &Shared, pick: impl Fn(&Workspace, &Project) -> bool) -> Vec<String> {
    let guard = shared.projects.lock();
    let Some(model) = guard.as_ref() else {
        return Vec::new();
    };
    let ws = model.workspace();
    let picked = ws.projects.iter().filter(|p| waits(p) && pick(ws, p));
    picked.map(|p| p.root.as_str().to_owned()).collect()
}

/// Those of `project`, or of every project.
pub(super) fn waiting(shared: &Shared, project: Option<&str>) -> Vec<String> {
    roots(shared, |ws, p| {
        project.is_none_or(|reference| ws.resolve(reference).is_ok_and(|at| ws.projects[at].id == p.id))
    })
}

impl Git {
    /// `project.add` of `dir` on a machine where git cannot be used: the repository it is in, or `dir` itself, as a folder.
    pub(super) fn add_without_git(
        shared: &Shared,
        dir: &str,
        name: Option<&str>,
        lacking: WaitsFor,
    ) -> Result<Outcome<ProjectView>, ErrorBody> {
        let ceilings: Vec<PathBuf> = std::env::var_os("GIT_CEILING_DIRECTORIES")
            .map(|list| std::env::split_paths(&list).collect())
            .unwrap_or_default();
        let repository = find::checkout_above(Path::new(dir), Path::new(&shared.info.env.home), &ceilings);
        // Under the path git will know it by.
        let repository = repository.map(|at| std::fs::canonicalize(&at).unwrap_or(at));
        let mut guard = shared.projects.lock();
        let model = guard.as_mut().ok_or_else(|| shared.no_model())?;
        let mut added = match &repository {
            Some(root) => {
                let root = model.resolve_path(&root.to_string_lossy())?;
                model.add_folder(root.as_str(), name, Some(lacking))?
            }
            None => model.add_folder(dir, name, Some(WaitsFor::Repository))?,
        };
        shared.projects.publish(&std::mem::take(&mut added.events));
        Ok(added)
    }

    /// Asks git about the folder projects at `roots` that are repositories now. No model lock is held while it runs.
    pub(super) fn settle(&self, shared: &Shared, roots: &[String]) {
        for root in roots.iter().filter(|root| find::is_main_checkout(Path::new(root))) {
            let said = match self.repository(shared, root) {
                Ok((found, _)) => Ok(found),
                Err(err) => match lacking(err.code) {
                    Some(lacking) => Err(lacking),
                    None => {
                        tracing::warn!(%root, error = %err.message, "a folder project cannot become a git project");
                        continue;
                    }
                },
            };
            let mut guard = shared.projects.lock();
            let Some(model) = guard.as_mut() else { return };
            match model.settle_folder(root, &said) {
                Ok(done) => shared.projects.publish(&done.events),
                Err(err) => tracing::warn!(%root, error = %err.message, "cannot save what a folder project is"),
            }
            drop(guard);
            if said.is_ok() {
                self.refresh(root, Scope::Project, None);
            }
        }
    }

    /// [`Git::settle`] on a thread of its own.
    pub(super) fn settle_soon(&self, roots: Vec<String>) {
        let Some(shared) = self.shared().filter(|_| !roots.is_empty()) else {
            return;
        };
        let started = thread::Builder::new()
            .name("zk-folders".to_owned())
            .spawn(move || shared.git.settle(&shared, &roots));
        if let Err(err) = started {
            tracing::warn!(%err, "cannot look for new repositories");
        }
    }

    /// A command in terminal `id` finished, `git init` or an install of git maybe. As every git, only while the user looks.
    pub(super) fn settle_after_command(&self, id: &TermId) {
        let Some(shared) = self.shared().filter(|shared| !shared.hub.focused().is_empty()) else {
            return;
        };
        self.settle_soon(roots(&shared, |ws, p| {
            let terminal = ws.terminals.iter().find(|t| t.id == *id);
            terminal.is_some_and(|t| p.root == t.worktree)
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_or_old_git_makes_a_folder() {
        assert_eq!(lacking(ErrorCode::GitMissing), Some(WaitsFor::Git));
        assert_eq!(lacking(ErrorCode::GitTooOld), Some(WaitsFor::NewerGit));
        for code in [ErrorCode::NotARepo, ErrorCode::GitFailed] {
            assert_eq!(lacking(code), None);
        }
    }
}
