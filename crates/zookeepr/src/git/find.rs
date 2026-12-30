//! Finds a repository without git, for a machine that has none (user, 2026-12-27): whether a directory is in one, from the
//! `.git` entries above it. Nothing but those is read, so a huge home costs as much as an empty one.

use std::fs;
use std::path::{Path, PathBuf};

use crate::files::here::Here;
use crate::files::path::is_share;

/// The main checkout `at` has a `.git` of: itself, or for a linked worktree the checkout it belongs to.
fn checkout_at(at: &Path) -> Option<PathBuf> {
    if Here::inside(at, ".git/HEAD").is_ok_and(|head| head.is_file()) {
        return Some(at.to_owned());
    }
    // A linked worktree or a submodule: `gitdir: <where its data is>`.
    let text = String::from_utf8(Here::inside(at, ".git").ok()?.bytes().ok()?).ok()?;
    let data = at.join(text.strip_prefix("gitdir:")?.trim());
    // A file of a checkout that is here sends nobody to a share.
    let share = |path: &Path| cfg!(windows) && is_share(&path.to_string_lossy());
    let away = share(&data) && !share(at);
    let main = data
        .parent()
        .filter(|dir| dir.ends_with(".git/worktrees"))
        .and_then(|dir| dir.parent()?.parent());
    Some(
        main.filter(|main| !away && Here::named(main).is_ok_and(|main| main.is_dir()))
            .unwrap_or(at)
            .to_owned(),
    )
}

/// Whether `at` is the top of a checkout: a main one, a linked worktree or a submodule.
#[must_use]
pub fn has_git(at: &Path) -> bool {
    checkout_at(at).is_some()
}

/// Whether `at` is where a repository keeps its data, not a checkout. For a submodule, or a repository made with
/// `--separate-git-dir`, git lists this directory in the place of the main checkout.
#[must_use]
pub fn is_git_dir(at: &Path) -> bool {
    // whose-path: git itself just named it.
    at.join("HEAD").is_file() && at.join("objects").is_dir() && at.join("refs").is_dir()
}

/// Whether the checkout `top` has its data in the git directory `dir` itself, not as a linked worktree of it.
#[must_use]
pub fn is_checkout_of(top: &Path, dir: &Path) -> bool {
    // whose-path: git itself went there to find this checkout.
    let data = fs::read_to_string(top.join(".git")).ok();
    let data = data.as_deref().and_then(|text| text.strip_prefix("gitdir:"));
    // whose-path: as above.
    let real = |path: &Path| fs::canonicalize(path).ok();
    data.is_some_and(|data| real(&top.join(data.trim())).is_some_and(|data| Some(data) == real(dir)))
}

/// Whether `top`, the repository found for `dir`, is the home folder with `dir` a folder in it. Who keeps his settings in a
/// repository there does not mean all of home when he adds `~/notes`.
#[must_use]
pub fn only_home(top: &Path, dir: &Path, home: &Path) -> bool {
    // whose-path: the home folder and folders the user named.
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let home = real(home);
    real(top) == home && real(dir) != home
}

/// The main checkout of the repository `dir` is in, looked for upwards as git does: not from `ceilings`
/// (`GIT_CEILING_DIRECTORIES`) on.
#[must_use]
pub fn checkout_above(dir: &Path, home: &Path, ceilings: &[PathBuf]) -> Option<PathBuf> {
    let found = dir
        .ancestors()
        .enumerate()
        .take_while(|(up, at)| *up == 0 || !ceilings.iter().any(|c| c == at))
        .find_map(|(_, at)| checkout_at(at))?;
    (!only_home(&found, dir, home)).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::scratch::Scratch;

    fn repository(at: &Path) {
        fs::create_dir_all(at.join(".git")).unwrap();
        fs::write(at.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }

    #[test]
    fn a_repository_is_found_from_below_and_from_its_worktrees() {
        let t = Scratch::new("find-below");
        let (home, app) = (t.path().join("home"), t.path().join("home/app"));
        let above = |dir: &Path| checkout_above(dir, &home, &[t.path().to_owned()]);
        repository(&app);
        fs::create_dir_all(app.join("src/deep")).unwrap();
        fs::create_dir_all(home.join("notes")).unwrap();
        assert_eq!(above(&app), Some(app.clone()));
        assert_eq!(above(&app.join("src/deep")), Some(app.clone()));
        assert_eq!(above(&home.join("notes")), None);
        // What is called `.git` and is none.
        fs::create_dir_all(home.join("notes/.git")).unwrap();
        assert_eq!(above(&home.join("notes")), None);
        assert!(has_git(&app) && !has_git(&app.join("src")));

        let data = app.join(".git/worktrees/fix");
        for (name, gitdir, main) in [
            ("fix", data.display().to_string(), &app),
            // As git 2.48 writes it on request.
            (
                "near",
                "../app/.git/worktrees/near".to_owned(),
                &home.join("near/../app"),
            ),
            ("lost", "/gone/.git/worktrees/lost".to_owned(), &home.join("lost")),
            ("module", "../app/.git/modules/module".to_owned(), &home.join("module")),
        ] {
            let at = home.join(name);
            fs::create_dir_all(&at).unwrap();
            fs::write(at.join(".git"), format!("gitdir: {gitdir}\n")).unwrap();
            assert_eq!(above(&at).as_ref(), Some(main), "{name}");
            assert!(has_git(&at), "{name}");
        }
    }

    #[test]
    fn a_repository_of_the_home_folder_is_not_that_of_what_is_in_it() {
        let t = Scratch::new("find-home");
        let home = t.path().join("home");
        fs::create_dir_all(home.join("notes")).unwrap();
        repository(&home);
        assert_eq!(checkout_above(&home, &home, &[]), Some(home.clone()));
        assert_eq!(checkout_above(&home.join("notes"), &home, &[t.path().to_owned()]), None);
        assert_eq!(checkout_above(&home.join("notes"), t.path(), &[]), Some(home));
    }

    #[test]
    fn nothing_is_looked_for_above_a_ceiling() {
        let t = Scratch::new("find-ceiling");
        let (top, dir) = (t.path().join("top"), t.path().join("top/a/b"));
        fs::create_dir_all(&dir).unwrap();
        repository(&top);
        let nowhere = Path::new("/nowhere");
        for (ceiling, found) in [("top/a", false), ("top", false), ("top/a/b", true)] {
            let above = checkout_above(&dir, nowhere, &[t.path().join(ceiling)]);
            assert_eq!(above.is_some(), found, "{ceiling}");
        }
    }
}
