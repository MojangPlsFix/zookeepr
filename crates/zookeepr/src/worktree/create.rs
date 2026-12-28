//! `worktree create` (M2.P1, P9; D33, D33a; PLAN §Create flow, "Git command table" G3, G4, G8–G11): the branch
//! source (new, existing local, or `origin/x` as tracking branch `x`), reuse of any worktree that already has the
//! branch checked out (wherever it lives), the sibling `<repo-parent>/<repo>.worktrees/<slug>` location, the base
//! of a new branch (`--from`, fetched first when it names `origin/<default>`; else a best-effort 10 s fetch and
//! `origin/<default>`, the local default, or the main checkout's `HEAD`), and `git worktree add`. Nothing is
//! written to git config. Runs under the project's mutation lock, which the caller holds. Pure over the injected
//! [`GitIo`] and path probe.

use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::worktree::WorktreeCreate;

use super::{branch_of, listing};
use crate::exec::ExecRequest;
use crate::git::porcelain::{RefRow, Worktree};
use crate::git::resolve::{self, HEADS, ORIGIN};
use crate::git::run::{self, GitIo};
use crate::git::script;
use crate::model::PathStyle;
use zookeepr_proto::slug::slug;

/// G10's fixed timeout (D33: no setting).
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// G9's timeout, and that of resolving `--from`.
pub const VALIDATE_TIMEOUT: Duration = Duration::from_secs(5);
/// G11's timeout.
pub const ADD_TIMEOUT: Duration = Duration::from_secs(600);

/// The project a worktree is created in.
#[derive(Clone, Copy, Debug)]
pub struct Repo<'a> {
    /// The main checkout, in the environment's syntax.
    pub root: &'a str,
    pub style: PathStyle,
}

/// Where the new worktree's branch comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A new branch, from `from` or the default base.
    New { branch: String, from: Option<String> },
    /// An existing local branch.
    Local(String),
    /// `origin/<branch>` with no local `<branch>`: checked out as a new tracking branch.
    Remote(String),
}

/// What `worktree create` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Created {
    /// False when an existing checkout of the branch was reused.
    pub created: bool,
    pub branch_created: bool,
    pub base: Option<String>,
    pub fetched: bool,
    /// The worktree's directory: git's spelling for a reused one, the sibling path for a new one.
    pub path: String,
    /// G3 after the change, for the model.
    pub listing: Vec<Worktree>,
}

fn invalid_branch(message: String) -> ErrorBody {
    ErrorBody::new(ErrorCode::InvalidBranch, message)
}

/// The source the params ask for, before git is asked: `Local` holds the `--existing` name as written, which G4
/// resolves later. `--existing` takes neither `--branch` nor `--from` (R14); `--prompt` needs `--agent` (the agent
/// itself starts in the IO shell, M3.A12).
pub fn requested(ask: &WorktreeCreate) -> Result<Source, ErrorBody> {
    if ask.agent.is_none() && ask.prompt.is_some() {
        return Err(ErrorBody::bad_request("--prompt needs --agent"));
    }
    match (&ask.existing, &ask.branch, &ask.from) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
            Err(ErrorBody::bad_request("--existing takes neither --branch nor --from"))
        }
        (Some(existing), None, None) => Ok(Source::Local(existing.clone())),
        (None, branch, from) => Ok(Source::New {
            branch: branch.clone().unwrap_or_else(|| ask.name.clone()),
            from: from.clone(),
        }),
    }
}

/// `<repo-parent>/<repo>.worktrees/<slug>` in the root's syntax (D33; no override).
#[must_use]
pub fn sibling(root: &str, slug: &str, style: PathStyle) -> String {
    let sep = match style {
        PathStyle::Windows => '\\',
        PathStyle::Posix => '/',
    };
    let root = root.trim_end_matches(sep);
    let (parent, repo) = root.rsplit_once(sep).unwrap_or(("", root));
    format!("{parent}{sep}{repo}.worktrees{sep}{slug}")
}

fn has(refs: &[RefRow], prefix: &str, name: &str) -> bool {
    refs.iter().any(|r| r.refname.strip_prefix(prefix) == Some(name))
}

/// G9: whether git accepts `branch` as a branch name exactly as written.
fn validate(io: &mut impl GitIo, root: &str, branch: &str) -> Result<(), ErrorBody> {
    let req = script::git(root, &["check-ref-format", "--branch", branch]).timeout(VALIDATE_TIMEOUT);
    let out = io.run(req).map_err(|e| resolve::failure("check-ref-format", &e))?;
    if out.code == Some(0) && out.stdout.trim_end_matches('\n') == branch {
        return Ok(());
    }
    Err(invalid_branch(format!("{branch:?} is not a valid branch name")))
}

/// An `--existing` name against G4: a local branch; else `origin/x` (or `x` only on `origin`) as tracking branch
/// `x`, unless a local `x` exists, which is used as it is (R9).
fn existing(name: &str, refs: &[RefRow]) -> Result<Source, ErrorBody> {
    if has(refs, HEADS, name) {
        return Ok(Source::Local(name.to_owned()));
    }
    let remote = name.strip_prefix("origin/").filter(|x| has(refs, ORIGIN, x));
    let remote = remote.or_else(|| has(refs, ORIGIN, name).then_some(name));
    match remote {
        Some(x) if has(refs, HEADS, x) => Ok(Source::Local(x.to_owned())),
        Some(x) => Ok(Source::Remote(x.to_owned())),
        None => Err(invalid_branch(format!("no local or origin branch {name:?}"))),
    }
}

fn g4(io: &mut impl GitIo, root: &str) -> Result<Vec<RefRow>, ErrorBody> {
    let out = io
        .run(script::refs_request(root))
        .map_err(|e| resolve::failure("for-each-ref", &e))?;
    if out.code != Some(0) {
        return Err(resolve::exited("for-each-ref", &out));
    }
    script::refs_result(&out)
        .ok_or_else(|| ErrorBody::new(ErrorCode::GitFailed, "git for-each-ref printed unreadable output"))
}

/// The best-effort G10 of `origin <default>`: whether it succeeded.
fn fetch(io: &mut impl GitIo, root: &str, default: &str) -> bool {
    let fetch = script::git(root, &["fetch", "--quiet", "--no-tags", "origin", default]).timeout(FETCH_TIMEOUT);
    io.run(fetch).is_ok_and(|out| out.code == Some(0))
}

/// Whether the main checkout is on a branch without a commit, as after `git init`.
fn is_unborn(main: &Worktree) -> bool {
    let head = main.head.as_deref().unwrap_or_default();
    main.branch.is_some() && !head.is_empty() && head.bytes().all(|c| c == b'0')
}

/// `git_failed` for a new branch that would start where there is no commit; `others`: there are other branches.
fn no_commit(root: &str, others: bool) -> ErrorBody {
    let name = root.rsplit(['/', '\\']).next().unwrap_or(root);
    let (message, hint) = if others {
        (
            format!("{name} is on a branch that has no commit yet. Commit once, or choose the branch to start from."),
            "commit in the main checkout, or pass --from",
        )
    } else {
        (
            format!("{name} has no commit yet. Commit once, then create the worktree."),
            "commit in the main checkout first",
        )
    };
    ErrorBody::new(ErrorCode::GitFailed, message).with_hint(hint)
}

/// The base of a new branch and whether a fetch succeeded: `from` as given (resolved; fetched first only when it
/// names the remote default `origin/<default>`, D33's fresh base); else `origin/<default>` after a best-effort
/// G10, the local default, or what the main checkout's `HEAD` names (R10).
fn base(
    io: &mut impl GitIo,
    root: &str,
    from: Option<&str>,
    listing: &[Worktree],
    refs: &[RefRow],
) -> Result<(String, bool), ErrorBody> {
    let unborn = listing.first().filter(|main| is_unborn(main));
    if let Some(from) = from {
        let fetched = match from.strip_prefix("origin/") {
            Some(branch) => match default_base(probe(io, root).as_deref(), listing) {
                Some(Base::Origin(default)) if default == branch => fetch(io, root, &default),
                _ => false,
            },
            None => false,
        };
        let commit = format!("{from}^{{commit}}");
        let args = ["rev-parse", "--verify", "--quiet", "--end-of-options", &commit];
        let out = io
            .run(script::git(root, &args).timeout(VALIDATE_TIMEOUT))
            .map_err(|e| resolve::failure("rev-parse", &e))?;
        if out.code != Some(0) {
            if unborn.is_some_and(|main| from == "HEAD" || branch_of(main) == Some(from)) {
                return Err(no_commit(root, !refs.is_empty()));
            }
            return Err(invalid_branch(format!("{from:?} names no commit")));
        }
        return Ok((from.to_owned(), fetched));
    }
    let default = probe(io, root);
    if default.is_none() && unborn.is_some() {
        return Err(no_commit(root, !refs.is_empty()));
    }
    match default_base(default.as_deref(), listing) {
        Some(Base::Origin(default)) => {
            let fetched = fetch(io, root, &default);
            Ok((format!("origin/{default}"), fetched))
        }
        Some(Base::Named(name)) => Ok((name, false)),
        None => Err(ErrorBody::new(
            ErrorCode::GitFailed,
            "the main checkout names no branch or commit",
        )),
    }
}

/// G8's default ref; `None` when git fails or names none.
pub fn probe(io: &mut impl GitIo, root: &str) -> Option<String> {
    io.run(resolve::default_branch_request(root))
        .ok()
        .filter(|out| out.code == Some(0))
        .and_then(|out| resolve::default_ref(out.stdout.as_bytes()))
}

/// The default base of a new branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Base {
    /// `origin/<branch>`, fetched first.
    Origin(String),
    /// A local branch, or the main checkout's detached commit.
    Named(String),
}

impl Base {
    /// The ref as `--from` would name it.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Base::Origin(branch) => format!("origin/{branch}"),
            Base::Named(name) => name.clone(),
        }
    }
}

/// The default base from G8's `default_ref`: `origin/<default>` or the local default; without one, what the main
/// checkout's `HEAD` names (R10).
#[must_use]
pub fn default_base(default_ref: Option<&str>, listing: &[Worktree]) -> Option<Base> {
    if let Some(full) = default_ref {
        return Some(match full.strip_prefix(ORIGIN) {
            Some(branch) => Base::Origin(branch.to_owned()),
            None => Base::Named(full.strip_prefix(HEADS).unwrap_or(full).to_owned()),
        });
    }
    let main = listing.first();
    main.and_then(branch_of)
        .or_else(|| main.and_then(|w| w.head.as_deref()))
        .map(|head| Base::Named(head.to_owned()))
}

/// G11 for `source` at `path`.
#[must_use]
pub fn add_request(root: &str, source: &Source, path: &str, base: Option<&str>) -> ExecRequest {
    let remote;
    let args: Vec<&str> = match source {
        Source::New { branch, .. } => {
            let mut args = vec!["worktree", "add", "--no-track", "-b", branch, path];
            args.extend(base);
            args
        }
        Source::Local(branch) => vec!["worktree", "add", path, branch],
        Source::Remote(branch) => {
            remote = format!("origin/{branch}");
            vec!["worktree", "add", "--track", "-b", branch, path, &remote]
        }
    };
    script::git(root, &args).timeout(ADD_TIMEOUT)
}

/// Runs the create flow for `ask` in `repo`; `exists` probes a path. The caller holds the project's mutation lock.
pub fn create(
    io: &mut impl GitIo,
    exists: impl Fn(&str) -> bool,
    repo: Repo<'_>,
    ask: &WorktreeCreate,
) -> Result<Created, ErrorBody> {
    let wanted = requested(ask)?;
    let slug = slug(&ask.name, repo.style == PathStyle::Windows)?;
    if let Source::New { branch, .. } = &wanted {
        validate(io, repo.root, branch)?;
    }
    let before = listing(io, repo.root)?;
    let refs = g4(io, repo.root)?;
    let source = match wanted {
        Source::Local(name) => existing(&name, &refs)?,
        new => new,
    };
    if let Source::Remote(branch) = &source {
        validate(io, repo.root, branch)?;
    }
    let local = match &source {
        Source::New { branch, .. } | Source::Local(branch) => Some(branch.as_str()),
        Source::Remote(_) => None,
    };
    if let Some(open) = local.and_then(|b| before.iter().find(|w| branch_of(w) == Some(b))) {
        return Ok(Created {
            created: false,
            branch_created: false,
            base: None,
            fetched: false,
            path: open.path.clone(),
            listing: before,
        });
    }
    if let Source::New { branch, .. } = &source
        && has(&refs, HEADS, branch)
    {
        return Err(
            invalid_branch(format!("branch {branch:?} exists already")).with_hint(format!("--existing {branch}"))
        );
    }
    let path = sibling(repo.root, &slug, repo.style);
    if exists(&path) {
        return Err(ErrorBody::new(ErrorCode::PathExists, format!("{path} exists already")));
    }
    let (base, fetched) = match &source {
        Source::New { from, .. } => {
            let (base, fetched) = base(io, repo.root, from.as_deref(), &before, &refs)?;
            (Some(base), fetched)
        }
        Source::Local(_) | Source::Remote(_) => (None, false),
    };
    let out = run::mutation(io, add_request(repo.root, &source, &path, base.as_deref()))
        .map_err(|e| resolve::failure("worktree add", &e))?;
    if out.code != Some(0) {
        return Err(resolve::exited("worktree add", &out));
    }
    Ok(Created {
        created: true,
        branch_created: !matches!(source, Source::Local(_)),
        base,
        fetched,
        listing: listing(io, repo.root)?,
        path,
    })
}

#[cfg(test)]
#[path = "create_tests.rs"]
mod tests;
