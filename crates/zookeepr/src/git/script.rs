//! Refresh commands as runner requests, and their output (pure). Linux/WSL: one `sh -s` batch per project running
//! G3 + G4 + G5 for every listed worktree (PLAN "Git command table"). Windows: one `git` call per command, only
//! for the worktrees in scope.

use std::time::Duration;

use super::porcelain::{self, Batch, RefRow, Status, Worktree};
use crate::exec::{ExecOutput, ExecRequest};

/// Timeout of one G3, G4 or G5 call.
pub const STEP_TIMEOUT: Duration = Duration::from_secs(10);
/// Worktrees a batch timeout allows for at least, before the project's size is known.
pub const MIN_BATCH_WORKTREES: usize = 4;
/// Output kept per refresh call (8 MiB, above the runner's default): a large dirty tree's status fits, a runaway
/// one loses its tail section only.
pub const MAX_OUTPUT: usize = 8_388_608;
/// Environment of every git process (PLAN "Git command table" preamble). The last three are `-c core.fsmonitor=false`:
/// a program a repository's configuration names must not run because its status is read.
pub const GIT_ENV: [(&str, &str); 6] = [
    ("LC_ALL", "C"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
    ("GIT_CONFIG_VALUE_0", "false"),
];
/// G4 format: `%(refname) NUL %(upstream:short) NUL %(upstream:track,nobracket) NUL %(committerdate:unix)`.
pub const REFS_FORMAT: &str =
    "--format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)";

/// The batch, run as `sh -s -- <root> <normal|no> [<worktree>]`, the last one left out: its status was read before. Every git reads `/dev/null`, never the script on stdin.
/// Sections: `L` listing (absent when G3 failed), `R` refs (followed by `F` `R` when G4 failed), then per
/// listed worktree `S<path>` status and `T<path>` the `/proc/uptime` lines read around it. Only builtins between
/// the git calls, and the listing's subshell `exec`s git, so every git is a direct child of this one shell. `$()`
/// drops the listing's trailing newlines; `L` gets git's final empty line back.
pub const BATCH_SCRIPT: &str = r#"root=$1 u=$2 read=$3
if l=$(exec git -C "$root" worktree list --porcelain </dev/null); then
printf '\036L\0%s\n\n' "$l"
printf '\036R\0'
git -C "$root" for-each-ref '--format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)' refs/heads refs/remotes/origin </dev/null || printf '\036FR\0'
fi
IFS='
'
set -f
for x in $l; do
case $x in 'worktree '*) ;; *) continue ;; esac
d=${x#worktree }
[ "$d" = "$read" ] && continue
read -r t0 </proc/uptime || t0=
printf '\036S%s\0' "$d"
git -C "$d" --no-optional-locks status --porcelain=v2 --branch -z "--untracked-files=$u" </dev/null
read -r t1 </proc/uptime || t1=
printf '\036T%s\0%s\n%s' "$d" "$t0" "$t1"
done
"#;

/// Whether G5 lists untracked files; `No` after the project was found slow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untracked {
    Normal,
    No,
}

impl Untracked {
    /// The `--untracked-files=` value.
    #[must_use]
    pub const fn mode(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::No => "no",
        }
    }
}

fn with_env(mut req: ExecRequest) -> ExecRequest {
    for (k, v) in GIT_ENV {
        req = req.env(k, v);
    }
    req.max_output(MAX_OUTPUT)
}

/// Batch timeout: one step each for G3 and G4, one per worktree last listed (at least [`MIN_BATCH_WORKTREES`]).
#[must_use]
pub fn batch_timeout(known: usize) -> Duration {
    let steps = known.max(MIN_BATCH_WORKTREES).saturating_add(2);
    STEP_TIMEOUT.saturating_mul(u32::try_from(steps).unwrap_or(u32::MAX))
}

/// The Linux/WSL batch for `root`.
#[must_use]
pub fn batch_request(root: &str, untracked: Untracked, known: usize, read: Option<&str>) -> ExecRequest {
    let argv = ["sh", "-s", "--", root, untracked.mode()];
    with_env(ExecRequest::new(argv.into_iter().chain(read)))
        .stdin(BATCH_SCRIPT)
        .timeout(batch_timeout(known))
}

/// One git call of the per-command path: `git -c core.longpaths=true -C <dir> <args…>`.
pub(crate) fn git(dir: &str, args: &[&str]) -> ExecRequest {
    let head = ["git", "-c", "core.longpaths=true", "-C", dir];
    with_env(ExecRequest::new(head.iter().chain(args).copied())).timeout(STEP_TIMEOUT)
}

/// G3 at the project root.
#[must_use]
pub fn list_request(root: &str) -> ExecRequest {
    git(root, &["worktree", "list", "--porcelain"])
}

/// G4 at the project root.
#[must_use]
pub fn refs_request(root: &str) -> ExecRequest {
    git(
        root,
        &["for-each-ref", REFS_FORMAT, "refs/heads", "refs/remotes/origin"],
    )
}

/// G5 in one worktree.
#[must_use]
pub fn status_request(worktree: &str, untracked: Untracked) -> ExecRequest {
    let u = format!("--untracked-files={}", untracked.mode());
    git(
        worktree,
        &["--no-optional-locks", "status", "--porcelain=v2", "--branch", "-z", &u],
    )
}

fn succeeded(out: &ExecOutput) -> Option<&[u8]> {
    (out.code == Some(0)).then_some(out.stdout.as_bytes())
}

/// Parsed G3 output; `None` when git failed or the listing is malformed or empty.
#[must_use]
pub fn list_result(out: &ExecOutput) -> Option<Vec<Worktree>> {
    porcelain::parse_worktree_list(succeeded(out)?)
        .ok()
        .filter(|l| !l.is_empty())
}

/// Parsed G4 output; `None` when git failed.
#[must_use]
pub fn refs_result(out: &ExecOutput) -> Option<Vec<RefRow>> {
    porcelain::parse_for_each_ref(succeeded(out)?).ok()
}

/// Parsed G5 output; `None` when git failed.
#[must_use]
pub fn status_result(out: &ExecOutput) -> Option<Status> {
    porcelain::parse_status_v2(succeeded(out)?).ok()
}

/// Seconds since boot from a `/proc/uptime` line (`"12345.67 89012.34"`).
fn uptime(line: &str) -> Option<f64> {
    line.split_whitespace().next()?.parse().ok()
}

/// Time between the two `/proc/uptime` lines of a `T` section; `None` when either is missing or they run backwards.
#[must_use]
pub fn uptime_span(body: &[u8]) -> Option<Duration> {
    let body = String::from_utf8_lossy(body);
    let (t0, t1) = body.split_once('\n')?;
    Duration::try_from_secs_f64(uptime(t1)? - uptime(t0)?).ok()
}

/// Parses batch output: the porcelain sections, minus refs that `F R` marks failed, plus each G5's duration.
#[must_use]
pub fn parse_batch_output(out: &[u8]) -> (Batch, Vec<Duration>) {
    let mut batch = porcelain::parse_batch(out);
    let mut times = Vec::new();
    for s in porcelain::split_batch(out) {
        match (s.tag, s.arg) {
            (b'F', b"R") => batch.refs = None,
            (b'T', _) => times.extend(uptime_span(s.body)),
            _ => {}
        }
    }
    (batch, times)
}
