//! Worktree create, reuse and remove (M2.P1, P6, P9; D33, D33a, D35; PLAN §Create flow, §Remove flow). Each flow
//! is deciding code over an injected [`GitIo`]: it builds the git command table's requests, reads their output and
//! decides; the daemon's IO shell (`ipc::server::git::worktree`) supplies the runner, the filesystem probe, the
//! terminals and the model. `slug` names new folders; `branches` lists the sources a new worktree can start from;
//! `select` resolves worktree selectors.

pub mod branches;
pub mod create;
pub mod remove;
pub mod select;
pub mod slug;

use zookeepr_proto::error::{ErrorBody, ErrorCode};

use crate::git::list;
use crate::git::porcelain::Worktree;
use crate::git::resolve;
use crate::git::run::GitIo;
use crate::git::script;

/// G3 now: the worktrees of the project at `root` as git lists them, the main checkout first.
pub fn listing(io: &mut impl GitIo, root: &str) -> Result<Vec<Worktree>, ErrorBody> {
    let out = io
        .run(script::list_request(root))
        .map_err(|e| resolve::failure("worktree list", &e))?;
    if out.code != Some(0) {
        return Err(resolve::exited("worktree list", &out));
    }
    let mut listing = script::list_result(&out)
        .ok_or_else(|| ErrorBody::new(ErrorCode::GitFailed, "git worktree list printed no usable listing"))?;
    list::name_main(&mut listing, root);
    Ok(listing)
}

/// The local branch name of a listed worktree's checkout.
#[must_use]
pub fn branch_of(w: &Worktree) -> Option<&str> {
    w.branch
        .as_deref()
        .map(|full| full.strip_prefix(resolve::HEADS).unwrap_or(full))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::ExecError;
    use crate::git::run::tests::{Fake, out};

    #[test]
    fn listing_needs_a_successful_parseable_g3() {
        let mut io = Fake::new([out(0, "worktree /r\nHEAD abc\nbranch refs/heads/main\n\n", "")]);
        let l = listing(&mut io, "/r").unwrap();
        assert_eq!((l[0].path.as_str(), branch_of(&l[0])), ("/r", Some("main")));
        assert_eq!(io.commands(), ["worktree list --porcelain"]);

        let mut io = Fake::new([out(128, "", "fatal: index.lock': File exists")]);
        assert_eq!(listing(&mut io, "/r").unwrap_err().code, ErrorCode::GitFailed);
        assert_eq!(io.calls.len(), 1, "a read is never retried");
        let mut io = Fake::new([out(0, "", "")]);
        assert_eq!(listing(&mut io, "/r").unwrap_err().code, ErrorCode::GitFailed);
        let mut io = Fake::new([Err(ExecError::Spawn("no git".into()))]);
        assert_eq!(listing(&mut io, "/r").unwrap_err().code, ErrorCode::GitMissing);
    }

    #[test]
    fn branch_of_strips_heads_only() {
        let w = |b: Option<&str>| Worktree {
            branch: b.map(str::to_owned),
            ..Worktree::default()
        };
        assert_eq!(branch_of(&w(Some("refs/heads/feat/x"))), Some("feat/x"));
        assert_eq!(branch_of(&w(Some("refs/other"))), Some("refs/other"));
        assert_eq!(branch_of(&w(None)), None);
    }
}
