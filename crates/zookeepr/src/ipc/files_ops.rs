//! IO of `files.*`, `changes.*` and the questions that show them in the app: the worktree a selector names, the git
//! the core found, and the status refresh after the index changed. Runs off the connection, with no model lock held
//! while git or the filesystem is asked.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use zookeepr_proto::app_ask::AppOp;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::Against;
use zookeepr_proto::handshake::Caller;
use zookeepr_proto::model::{ProjectKind, Worktree};

use super::hub::ClientId;
use super::server::Shared;

mod notes;
use crate::changes;
use crate::core::dispatch::FilesOp;
use crate::files;
use crate::git::view::View;

/// How long the git calls of one request may take together.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// The worktree a request is about.
struct Place {
    record: Worktree,
    /// The project's main checkout; `None` for a folder without git.
    git_root: Option<String>,
}

/// The worktree `selector` names, the caller's without one.
fn place(shared: &Shared, selector: &str, caller: &Caller) -> Result<Place, ErrorBody> {
    let selector = if selector.is_empty() { "current" } else { selector };
    shared.git.read_branches(shared, Some(selector), caller);
    let guard = shared.projects.lock();
    let Some(model) = guard.as_ref() else {
        return Err(shared.no_model());
    };
    let record = model.workspace().select_worktree(selector, caller)?;
    let git_root = model
        .workspace()
        .projects
        .iter()
        .find(|project| project.id == record.project && project.kind == ProjectKind::Git)
        .map(|project| project.root.as_str().to_owned());
    drop(guard);
    if !Path::new(record.path.as_str()).is_dir() {
        return Err(ErrorBody::new(
            ErrorCode::PathNotFound,
            format!("{} is not there any more", record.path),
        ));
    }
    Ok(Place { record, git_root })
}

impl Place {
    fn root(&self) -> &str {
        self.record.path.as_str()
    }

    /// The git to ask about it, where it is one of git's.
    fn view<'a>(&'a self, run: &'a crate::git::Runner) -> Option<View<'a>> {
        self.git_root.as_ref().map(|_| View {
            run: &**run,
            root: self.root(),
            until: Instant::now() + ANSWER_WITHIN,
        })
    }

    fn need_view<'a>(&'a self, run: &'a crate::git::Runner) -> Result<View<'a>, ErrorBody> {
        self.view(run).ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::NotARepo,
                format!("{} is a folder without git: it has no changes to show", self.root()),
            )
        })
    }
}

fn value<T: Serialize>(answer: T) -> Result<Value, ErrorBody> {
    serde_json::to_value(answer).map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))
}

/// Carries out a `files.*` or `changes.*` request of connection `client`.
pub(crate) fn perform(shared: &Shared, client: ClientId, op: FilesOp, caller: &Caller) -> Result<Value, ErrorBody> {
    let run = shared.git.runner();
    let at = |selector: &str| place(shared, selector, caller);
    match op {
        FilesOp::List(params) => {
            let at = at(&params.worktree)?;
            value(files::list(at.root(), &params.dir, at.view(&run).as_ref())?)
        }
        FilesOp::Read(params) if params.own => value(files::read_own(at(&params.worktree)?.root(), &params.path)?),
        FilesOp::Read(params) => value(files::read(at(&params.worktree)?.root(), &params.path)?),
        FilesOp::Part(params) => value(files::part(at(&params.worktree)?.root(), &params)?),
        FilesOp::Icon(params) => value(files::icon(params)?),
        FilesOp::Find(params) => {
            let at = at(&params.worktree)?;
            match files::find(at.root(), &params.text, at.view(&run).as_ref()) {
                // Without a git to ask, the folder is walked.
                Err(err) if matches!(err.code, ErrorCode::GitMissing | ErrorCode::GitTooOld) => {
                    value(files::find(at.root(), &params.text, None)?)
                }
                found => value(found?),
            }
        }
        FilesOp::Changes(params) => {
            let at = at(&params.worktree)?;
            value(changes::list(
                &at.need_view(&run)?,
                &params.against,
                params.ignore_spacing,
            )?)
        }
        FilesOp::Diff(params) => {
            let at = at(&params.worktree)?;
            value(changes::diff(&at.need_view(&run)?, &params)?)
        }
        FilesOp::Version(params) => {
            let at = at(&params.worktree)?;
            value(changes::file(&at.need_view(&run)?, &params)?)
        }
        FilesOp::Bases(params) => {
            let at = at(&params.worktree)?;
            value(changes::bases(&at.need_view(&run)?, params.against.as_deref())?)
        }
        FilesOp::Note(op, app) => notes::perform(shared, client, op, app, caller),
        FilesOp::Stage(params) => {
            let at = at(&params.worktree)?;
            let view = at.need_view(&run)?;
            let done = match (&params.part, params.paths.as_slice()) {
                (None, paths) => changes::stage(&view, paths, params.stage),
                (Some(part), [path]) => changes::stage_part(&view, path, part, params.stage),
                (Some(_), _) => Err(ErrorBody::bad_request("a part is of one file")),
            };
            // Also after a failure: git may have done a part of it.
            if let Some(root) = &at.git_root {
                shared.git.refresh_worktree(root, at.root());
            }
            done.map(|()| json!({}))
        }
    }
}

/// `op` as the app gets it: a file or change it is to show is named by its worktree's id and checked to be one.
pub(crate) fn for_the_app(shared: &Shared, op: AppOp, caller: &Caller) -> Result<AppOp, ErrorBody> {
    match op {
        AppOp::FileOpen {
            worktree,
            path,
            line,
            focus,
        } => {
            let at = place(shared, &worktree, caller)?;
            let full = files::inside(at.root(), &path)?;
            if !fs::metadata(&full).is_ok_and(|meta| meta.is_file()) {
                return Err(ErrorBody::new(
                    ErrorCode::PathNotFound,
                    format!("no file {path} in {}", at.root()),
                ));
            }
            Ok(AppOp::FileOpen {
                worktree: at.record.id.as_str().to_owned(),
                path,
                line,
                focus,
            })
        }
        AppOp::ChangesOpen {
            worktree,
            against,
            path,
            focus,
        } => {
            let at = place(shared, &worktree, caller)?;
            let run = shared.git.runner();
            let view = at.need_view(&run)?;
            // A deleted file has changes and is not there: only the path's form is checked.
            if let Some(path) = &path {
                files::inside(at.root(), path)?;
            }
            match &against {
                Against::Commit => {}
                Against::Branch(branch) => drop(changes::base(&view, branch)?),
                Against::Unknown(_) => return Err(changes::unknown_against()),
            }
            Ok(AppOp::ChangesOpen {
                worktree: at.record.id.as_str().to_owned(),
                against,
                path,
                focus,
            })
        }
        other => Ok(other),
    }
}
