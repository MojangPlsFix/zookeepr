//! Project resolution (M2.G2; PLAN "Git command table" G2 and G8, §Command table `project add`; D31, D32, D37):
//! the requests that ask git whether a path is inside a work tree and which branch is the default, and the
//! decisions over their output. The main checkout itself is the first entry of the G3 listing
//! (`list::main_checkout`), so a path inside a linked worktree resolves to the main checkout too. Pure.

use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode, NO_WORK_TREE};

use super::script;
use crate::exec::{ExecError, ExecOutput, ExecRequest};

/// Timeout of G8.
pub const DEFAULT_BRANCH_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest stderr carried in a `git_failed` message.
pub const MAX_STDERR: usize = 4096;
/// The oldest git that worktrees work with (`rev-parse --path-format`).
pub const OLDEST_GIT: &str = "2.31";
/// The `--folder` hint of `not_a_repo`.
pub const FOLDER_HINT: &str = "pass --folder to add a plain folder";

/// G8's candidates, in the order they decide after `origin/HEAD`.
const DEFAULT_CANDIDATES: [&str; 4] = [
    "refs/remotes/origin/main",
    "refs/remotes/origin/master",
    "refs/heads/main",
    "refs/heads/master",
];
const ORIGIN_HEAD: &str = "refs/remotes/origin/HEAD";
/// Prefix of `origin`'s remote-tracking branches.
pub const ORIGIN: &str = "refs/remotes/origin/";
/// Prefix of local branches.
pub const HEADS: &str = "refs/heads/";

/// G2: `-C <path> rev-parse --path-format=absolute --show-toplevel --git-common-dir --is-bare-repository`.
#[must_use]
pub fn resolve_request(path: &str) -> ExecRequest {
    script::git(
        path,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-common-dir",
            "--is-bare-repository",
        ],
    )
}

/// G8 at the main checkout: `origin/HEAD` and the conventional default branches with their symbolic targets.
#[must_use]
pub fn default_branch_request(root: &str) -> ExecRequest {
    let mut args = vec!["for-each-ref", "--format=%(refname)%00%(symref)", ORIGIN_HEAD];
    args.extend(DEFAULT_CANDIDATES);
    script::git(root, &args).timeout(DEFAULT_BRANCH_TIMEOUT)
}

/// `s` cut to at most [`MAX_STDERR`] bytes on a character boundary.
fn clip(s: &str) -> &str {
    let mut end = s.len().min(MAX_STDERR);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `git_missing`, in words a user can act on.
#[must_use]
pub fn missing() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::GitMissing,
        "git is not installed, or it cannot be started. Worktrees need it.",
    )
    .with_hint("install git; if it is installed, see to it that it is on PATH and run `zookeepr core restart`")
}

/// `git_too_old`.
#[must_use]
pub fn too_old() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::GitTooOld,
        format!("The installed git is too old. Worktrees need git {OLDEST_GIT} or newer."),
    )
    .with_hint("update git")
}

/// The error of a git call that could not run or failed for a reason other than the ones `project add` names. What the
/// system said about it is only logged.
#[must_use]
pub fn failure(what: &str, err: &ExecError) -> ErrorBody {
    match err {
        ExecError::NoProgram | ExecError::Spawn(_) => {
            tracing::warn!(%err, "git cannot be started");
            missing()
        }
        ExecError::Timeout => ErrorBody::new(ErrorCode::GitFailed, format!("git {what} failed: it took too long")),
        ExecError::Io(_) | ExecError::Pool(_) => {
            tracing::warn!(%err, what, "git broke off");
            ErrorBody::new(
                ErrorCode::GitFailed,
                format!("git {what} failed: it broke off, try again"),
            )
        }
    }
}

/// `git_failed` for a call that ran and exited unsuccessfully, with its stderr.
#[must_use]
pub fn exited(what: &str, out: &ExecOutput) -> ErrorBody {
    let code = out.code.map_or_else(|| "a signal".to_owned(), |c| c.to_string());
    ErrorBody::new(
        ErrorCode::GitFailed,
        format!("git {what} exited with {code}: {}", clip(out.stderr.trim())),
    )
}

/// The work tree G2 found for the path: its top level (the main checkout or a linked worktree). A path outside
/// every repository is `not_a_repo` with the `--folder` hint; a bare repository or a `.git` directory has no
/// work tree and is refused the same way (bare layouts are deferred).
pub fn work_tree(path: &str, out: Result<ExecOutput, ExecError>) -> Result<String, ErrorBody> {
    let out = out.map_err(|err| failure("rev-parse", &err))?;
    if out.code != Some(0) {
        if out.stderr.contains("not a git repository") {
            return Err(no_repository(path));
        }
        if out.stderr.contains("must be run in a work tree") {
            return Err(bare(path));
        }
        return Err(exited("rev-parse", &out));
    }
    let mut lines = out.stdout.lines();
    match (lines.next(), lines.next(), lines.next()) {
        // One before 2.31 prints the option it does not know.
        (Some(first), ..) if first.starts_with("--path-format") => Err(too_old()),
        (_, _, Some("true")) => Err(bare(path)),
        (Some(top), Some(_), Some("false")) if !top.is_empty() => Ok(top.to_owned()),
        _ => Err(ErrorBody::new(
            ErrorCode::GitFailed,
            format!("git rev-parse printed unexpected output: {:?}", clip(&out.stdout)),
        )),
    }
}

/// `not_a_repo` with the `--folder` hint.
#[must_use]
pub fn no_repository(path: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::NotARepo, format!("{path} is not a git repository")).with_hint(FOLDER_HINT)
}

/// `not_a_repo` with the [`NO_WORK_TREE`] detail: `path` is in a bare repository or a `.git` directory, which the
/// app never adds as a folder in its place.
#[must_use]
pub fn bare(path: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::NotARepo,
        format!("{path} has no work tree (a bare repository or a .git directory)"),
    )
    .with_hint("add the repository's main checkout, or pass --folder to add a plain folder")
    .with_detail(NO_WORK_TREE)
}

/// The default base from G8 output (`refname NUL symref` lines), as a full ref: the `origin` branch `origin/HEAD`
/// points at, else the first of `origin/main`, `origin/master`, `main`, `master` that exists.
#[must_use]
pub fn default_ref(out: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(out);
    let rows: Vec<(&str, &str)> = text.lines().filter_map(|line| line.split_once('\0')).collect();
    let head = rows
        .iter()
        .find(|(name, _)| *name == ORIGIN_HEAD)
        .map(|(_, target)| *target)
        .filter(|target| target.strip_prefix(ORIGIN).is_some_and(|b| !b.is_empty()));
    if let Some(target) = head {
        return Some(target.to_owned());
    }
    DEFAULT_CANDIDATES
        .iter()
        .find(|c| rows.iter().any(|(name, _)| name == *c))
        .map(|c| (*c).to_owned())
}

/// The default branch from G8 output: [`default_ref`]'s branch name.
#[must_use]
pub fn default_branch(out: &[u8]) -> Option<String> {
    let full = default_ref(out)?;
    let name = full
        .strip_prefix(ORIGIN)
        .or_else(|| full.strip_prefix(HEADS))
        .unwrap_or(&full);
    Some(name.to_owned())
}

/// The distro of a WSL UNC path (`\\wsl.localhost\<d>\…`, `\\wsl$\<d>\…`, their `\\?\UNC\` and forward-slash
/// spellings; the host matched case-insensitively). A native daemon never runs Windows git on these (D32, R6).
#[must_use]
pub fn wsl_unc_distro(path: &str) -> Option<&str> {
    let unified = path.replace('\\', "/");
    let rest = unified
        .strip_prefix("//?/UNC/")
        .or_else(|| unified.strip_prefix("//"))?;
    let (host, tail) = rest.split_once('/')?;
    if !host.eq_ignore_ascii_case("wsl.localhost") && !host.eq_ignore_ascii_case("wsl$") {
        return None;
    }
    let distro_len = tail.find('/').unwrap_or(tail.len());
    if distro_len == 0 {
        return None;
    }
    // Same byte offsets in `path`: only `\` ↔ `/` differ.
    let start = path.len() - tail.len();
    Some(&path[start..start + distro_len])
}

/// The refusal of a WSL UNC path on this daemon, if `path` is one: `bad_request` naming the distro's environment.
#[must_use]
pub fn refuse_wsl_unc(path: &str) -> Option<ErrorBody> {
    let distro = wsl_unc_distro(path)?;
    Some(
        ErrorBody::bad_request(format!("{path} is inside the WSL distro {distro}"))
            .with_hint(format!("add it in environment wsl:{distro}, with its Linux path")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(code: Option<i32>, stdout: &str, stderr: &str) -> Result<ExecOutput, ExecError> {
        Ok(ExecOutput {
            code,
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
            stdout_truncated: false,
            stderr_truncated: false,
            elapsed: Duration::ZERO,
            bytes: Vec::new(),
        })
    }

    fn code(r: Result<String, ErrorBody>) -> ErrorCode {
        r.unwrap_err().code
    }

    #[test]
    fn requests_follow_the_command_table() {
        let g2 = resolve_request("/r/sub");
        assert_eq!(
            &g2.argv[1..],
            [
                "-c",
                "core.longpaths=true",
                "-C",
                "/r/sub",
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
                "--is-bare-repository"
            ]
        );
        assert_eq!(g2.timeout, script::STEP_TIMEOUT);
        assert!(g2.env.iter().any(|(k, v)| k == "LC_ALL" && v == "C"));
        let g8 = default_branch_request("/r");
        assert_eq!(
            &g8.argv[5..],
            [
                "for-each-ref",
                "--format=%(refname)%00%(symref)",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
                "refs/remotes/origin/master",
                "refs/heads/main",
                "refs/heads/master"
            ]
        );
        assert_eq!(g8.timeout, Duration::from_secs(5));
    }

    #[test]
    fn work_tree_classifies_g2() {
        assert_eq!(
            work_tree("/r/sub", out(Some(0), "/r\n/r/.git\nfalse\n", "")).unwrap(),
            "/r"
        );
        let not = work_tree(
            "/plain",
            out(
                Some(128),
                "",
                "fatal: not a git repository (or any of the parent directories): .git\n",
            ),
        )
        .unwrap_err();
        assert_eq!(not.code, ErrorCode::NotARepo);
        assert!(not.message.contains("/plain"));
        assert_eq!(not.hint.as_deref(), Some(FOLDER_HINT));
        let bare = work_tree(
            "/b.git",
            out(Some(128), "", "fatal: this operation must be run in a work tree\n"),
        )
        .unwrap_err();
        assert_eq!(
            (bare.code, bare.detail.as_deref()),
            (ErrorCode::NotARepo, Some(NO_WORK_TREE))
        );
        assert!(bare.hint.unwrap().contains("--folder"));
        assert_eq!(not.detail, None, "a plain directory may become a folder project");
        assert_eq!(
            work_tree("/b", out(Some(0), "/b\n/b/.git\ntrue\n", ""))
                .unwrap_err()
                .detail
                .as_deref(),
            Some(NO_WORK_TREE)
        );
        assert_eq!(
            code(work_tree("/b", out(Some(0), "\n/b\ntrue\n", ""))),
            ErrorCode::NotARepo
        );
        assert_eq!(
            code(work_tree("/b", out(Some(0), "/b\n/b/.git\ntrue\n", ""))),
            ErrorCode::NotARepo
        );
        let failed = work_tree("/r", out(Some(1), "", "  boom  ")).unwrap_err();
        assert_eq!(failed.code, ErrorCode::GitFailed);
        assert!(failed.message.ends_with("exited with 1: boom"), "{}", failed.message);
        let killed = work_tree("/r", out(None, "", "")).unwrap_err();
        assert!(killed.message.contains("exited with a signal"), "{}", killed.message);
        for odd in [
            "",
            "/r\n",
            "/r\n/r/.git\n",
            "\n/r/.git\nfalse\n",
            "/r\n/r/.git\nmaybe\n",
        ] {
            assert_eq!(
                code(work_tree("/r", out(Some(0), odd, ""))),
                ErrorCode::GitFailed,
                "{odd:?}"
            );
        }
    }

    #[test]
    fn spawn_failures_are_git_missing_others_git_failed() {
        for err in [ExecError::Spawn("No such file".into()), ExecError::NoProgram] {
            let e = work_tree("/r", Err(err)).unwrap_err();
            assert_eq!(e.code, ErrorCode::GitMissing);
            assert!(e.hint.unwrap().contains("git"));
            assert!(!e.message.contains("No such file"), "{}", e.message);
        }
        for err in [
            ExecError::Timeout,
            ExecError::Io("x".into()),
            ExecError::Pool("y".into()),
        ] {
            let e = work_tree("/r", Err(err)).unwrap_err();
            assert_eq!(e.code, ErrorCode::GitFailed);
            assert!(e.message.starts_with("git rev-parse failed: it "), "{}", e.message);
        }
    }

    /// What git 2.25 prints for the request, which it does not know the option of.
    #[test]
    fn an_old_git_is_named() {
        let old = out(Some(0), "--path-format=absolute\n/r\n.git\nfalse\n", "");
        assert_eq!(code(work_tree("/r", old)), ErrorCode::GitTooOld);
    }

    #[test]
    fn stderr_is_clipped_on_a_char_boundary() {
        let long = format!("{}é{}", "a".repeat(MAX_STDERR - 1), "b".repeat(10));
        let e = exited("worktree list", &out(Some(2), "", &long).unwrap());
        let tail = e.message.split_once(": ").unwrap().1;
        assert_eq!(tail.len(), MAX_STDERR - 1);
        assert!(tail.chars().all(|c| c == 'a'));
        let exact = "c".repeat(MAX_STDERR + 3);
        let e = exited("x", &out(Some(2), "", &exact).unwrap());
        assert_eq!(e.message.split_once(": ").unwrap().1.len(), MAX_STDERR);
    }

    #[test]
    fn default_branch_prefers_origin_head_then_the_conventional_names() {
        let row = |r: &str, s: &str| format!("{r}\0{s}\n");
        let head = row("refs/remotes/origin/HEAD", "refs/remotes/origin/trunk") + &row("refs/heads/main", "");
        assert_eq!(default_branch(head.as_bytes()).as_deref(), Some("trunk"));
        let order = row("refs/heads/main", "") + &row("refs/remotes/origin/master", "");
        assert_eq!(default_branch(order.as_bytes()).as_deref(), Some("master"));
        let both = row("refs/heads/master", "") + &row("refs/heads/main", "");
        assert_eq!(default_branch(both.as_bytes()).as_deref(), Some("main"));
        assert_eq!(
            default_branch(row("refs/remotes/origin/main", "").as_bytes()).as_deref(),
            Some("main")
        );
        let odd_head = row("refs/remotes/origin/HEAD", "refs/heads/x") + &row("refs/heads/master", "");
        assert_eq!(default_branch(odd_head.as_bytes()).as_deref(), Some("master"));
        let empty_head = row("refs/remotes/origin/HEAD", "refs/remotes/origin/");
        assert_eq!(default_branch(empty_head.as_bytes()), None);
        assert_eq!(default_branch(b""), None);
        assert_eq!(default_branch(b"refs/heads/main\n"), None, "rows need the NUL field");
        assert_eq!(default_branch(row("refs/heads/dev", "").as_bytes()), None);
        assert_eq!(
            default_ref(head.as_bytes()).as_deref(),
            Some("refs/remotes/origin/trunk")
        );
        assert_eq!(
            default_ref(order.as_bytes()).as_deref(),
            Some("refs/remotes/origin/master")
        );
        assert_eq!(default_ref(both.as_bytes()).as_deref(), Some("refs/heads/main"));
    }

    #[test]
    fn wsl_unc_paths_name_their_distro() {
        for (path, distro) in [
            (r"\\wsl.localhost\Ubuntu\home\u\app", "Ubuntu"),
            (r"\\wsl$\Ubuntu\home\u", "Ubuntu"),
            (r"\\WSL.LOCALHOST\Debian", "Debian"),
            (r"\\Wsl$\Ubuntu-22.04\x", "Ubuntu-22.04"),
            (r"\\?\UNC\wsl.localhost\Ubuntu\srv\x", "Ubuntu"),
            ("//wsl.localhost/Arch/home", "Arch"),
        ] {
            assert_eq!(wsl_unc_distro(path), Some(distro), "{path}");
        }
        for path in [
            r"\\fileserver\share\app",
            r"C:\src\app",
            "/home/u",
            r"\\wsl.localhost\\x",
            r"\\wsl.localhost",
            r"\\wsl.localhostx\U\x",
            r"\\?\C:\src",
            "",
        ] {
            assert_eq!(wsl_unc_distro(path), None, "{path}");
        }
        let e = refuse_wsl_unc(r"\\wsl$\Ubuntu\home\u\app").unwrap();
        assert_eq!(e.code, ErrorCode::BadRequest);
        assert!(e.hint.unwrap().contains("wsl:Ubuntu"));
        assert!(e.message.contains(r"\\wsl$\Ubuntu\home\u\app"));
        assert!(refuse_wsl_unc(r"C:\src").is_none());
    }
}
