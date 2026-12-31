//! Worktree selectors (PLAN §Conventions: `<worktree>` = id | `<project>/<branch-or-slug>` | path | `current`):
//! which known worktree a `worktree remove` names. Paths are in the caller's environment syntax; a relative one
//! is taken from the caller's cwd. Pure.

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::ids::ProjectId;
use zookeepr_proto::model::Worktree;

use crate::model::{PathStyle, base_name, contains, normalize};

/// What a selector is resolved against.
pub struct Scope<'a> {
    /// Every known worktree.
    pub records: &'a [Worktree],
    pub style: PathStyle,
    /// The project named by an id or name.
    pub project: &'a dyn Fn(&str) -> Option<ProjectId>,
    /// The caller's place, normalised: its terminal's worktree, else its cwd.
    pub place: Option<&'a str>,
    /// The caller's cwd, for relative paths.
    pub cwd: Option<&'a str>,
}

fn not_found(sel: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::WorktreeNotFound, format!("no worktree {sel:?}"))
}

/// The worktree whose directory holds `place` (the deepest one).
pub fn holding<'a>(style: PathStyle, records: &'a [Worktree], place: &str) -> Option<&'a Worktree> {
    records
        .iter()
        .filter(|w| contains(style, w.path.as_str(), place))
        .max_by_key(|w| w.path.as_str().len())
}

/// The worktree `sel` names.
pub fn select<'a>(scope: &Scope<'a>, sel: &str) -> Result<&'a Worktree, ErrorBody> {
    if let Some(w) = scope.records.iter().find(|w| w.id.as_str() == sel) {
        return Ok(w);
    }
    if sel == "current" {
        return scope
            .place
            .and_then(|place| holding(scope.style, scope.records, place))
            .ok_or_else(|| ErrorBody::new(ErrorCode::NotInWorktree, "the caller is not inside a known worktree"));
    }
    if let Some((project, rest)) = sel.split_once('/')
        && let Some(id) = (scope.project)(project)
    {
        let hits: Vec<&Worktree> = scope
            .records
            .iter()
            .filter(|w| w.project == id)
            .filter(|w| w.branch.as_deref() == Some(rest) || base_name(scope.style, w.path.as_str()) == rest)
            .collect();
        match hits[..] {
            [one] => return Ok(one),
            [] => {}
            _ => {
                let ids: Vec<&str> = hits.iter().map(|w| w.id.as_str()).collect();
                return Err(
                    ErrorBody::new(ErrorCode::Ambiguous, format!("{sel:?} names several worktrees"))
                        .with_hint(ids.join(", ")),
                );
            }
        }
    }
    let path = normalize(scope.style, sel)
        .ok()
        .or_else(|| {
            scope
                .cwd
                .and_then(|cwd| normalize(scope.style, &format!("{cwd}/{sel}")).ok())
        })
        .ok_or_else(|| not_found(sel))?;
    scope
        .records
        .iter()
        .find(|w| w.path.as_str() == path)
        .ok_or_else(|| not_found(sel))
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::model::{EnvId, EnvPath, worktree_id};

    use super::*;

    fn rec(project: &str, path: &str, branch: Option<&str>) -> Worktree {
        Worktree {
            hidden: false,
            style: Default::default(),
            id: worktree_id(&EnvId::Native, &EnvPath(path.into())),
            project: project.parse().unwrap(),
            env: EnvId::Native,
            name: base_name(PathStyle::Posix, path),
            path: EnvPath(path.into()),
            main: false,
            order: 0,
            branch: branch.map(str::to_owned),
            detached: None,
            locked: None,
            prunable: None,
            alias: None,
            group: None,
            status: None,
        }
    }

    fn records() -> Vec<Worktree> {
        vec![
            rec("p_1", "/src/app", Some("main")),
            rec("p_1", "/src/app.worktrees/feat-login", Some("feat/login")),
            rec("p_1", "/src/app.worktrees/x", Some("y")),
            rec("p_1", "/src/app.worktrees/y", Some("z")),
            rec("p_2", "/src/other.worktrees/feat-login", Some("feat/login")),
        ]
    }

    fn project(name: &str) -> Option<ProjectId> {
        match name {
            "app" | "p_1" => "p_1".parse().ok(),
            "other" => "p_2".parse().ok(),
            _ => None,
        }
    }

    fn scope<'a>(records: &'a [Worktree], place: Option<&'a str>, cwd: Option<&'a str>) -> Scope<'a> {
        Scope {
            records,
            style: PathStyle::Posix,
            project: &project,
            place,
            cwd,
        }
    }

    #[test]
    fn selector_forms() {
        // AC-WTREE-28 (resolution part).
        let r = records();
        let s = scope(
            &r,
            Some("/src/app.worktrees/feat-login/src"),
            Some("/src/app.worktrees"),
        );
        let login = r[1].id.as_str();
        for sel in [
            login,
            "app/feat-login",
            "app/feat/login",
            "p_1/feat-login",
            "/src/app.worktrees/feat-login",
            "/src/app.worktrees/feat-login/",
            "feat-login",
            "./feat-login",
            "current",
        ] {
            assert_eq!(select(&s, sel).unwrap().id.as_str(), login, "{sel}");
        }
        assert_eq!(select(&s, "other/feat-login").unwrap().id, r[4].id);
        assert_eq!(select(&s, "/src/app").unwrap().id, r[0].id);
        let e = select(&s, "app/y").unwrap_err();
        assert_eq!(e.code, ErrorCode::Ambiguous);
        assert_eq!(e.hint.unwrap(), format!("{}, {}", r[2].id, r[3].id));
        for sel in ["app/none", "nope/feat-login", "w_00000000", "/src/nowhere", "rel"] {
            assert_eq!(select(&s, sel).unwrap_err().code, ErrorCode::WorktreeNotFound, "{sel}");
        }
        let nowhere = scope(&r, Some("/tmp"), None);
        assert_eq!(select(&nowhere, "current").unwrap_err().code, ErrorCode::NotInWorktree);
        assert_eq!(
            select(&nowhere, "feat-login").unwrap_err().code,
            ErrorCode::WorktreeNotFound
        );
        let none = scope(&r, None, None);
        assert_eq!(select(&none, "current").unwrap_err().code, ErrorCode::NotInWorktree);
    }

    #[test]
    fn holding_prefers_the_deepest() {
        let r = records();
        assert_eq!(holding(PathStyle::Posix, &r, "/src/app/sub").unwrap().id, r[0].id);
        assert_eq!(
            holding(PathStyle::Posix, &r, "/src/app.worktrees/x").unwrap().id,
            r[2].id
        );
        assert!(holding(PathStyle::Posix, &r, "/src/apple").is_none());
    }
}
