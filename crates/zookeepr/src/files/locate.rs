//! Which file of a worktree a text in a terminal names: as it stands there, seen from the folder of the program, then from
//! the root of the worktree. Nothing outside the worktree is looked at, so a text cannot have Windows ask a server for a file
//! by standing under the pointer.

use std::fs;

use super::here::Here;
use super::path;

/// The path from the root of the worktree at `root` that `name` stands for, in the folder `from` below that root (`/` between
/// its parts, empty for the root itself); `None` for one that leads out of it. `home` is the folder `~` stands for.
fn below(windows: bool, root: &str, from: &str, home: Option<&str>, name: &str) -> Option<String> {
    let slashes = |text: &str| {
        if windows {
            text.replace('\\', "/")
        } else {
            text.to_owned()
        }
    };
    let name = match (name.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => format!("{}/{rest}", slashes(home).trim_end_matches('/')),
        _ => slashes(name),
    };
    let whole = name.starts_with('/') || windows && name.as_bytes().get(1) == Some(&b':');
    let (from, name) = if whole {
        ("", under(windows, &slashes(root), &name)?)
    } else {
        (from, name)
    };
    let mut parts: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            part => parts.push(part),
        }
    }
    let path = parts.join("/");
    path::below(windows, &path).is_ok().then_some(path)
}

/// `path` from the folder `root` on, both with `/`; `None` when it is not below it.
fn under(windows: bool, root: &str, path: &str) -> Option<String> {
    let root = root.trim_end_matches('/');
    let (head, rest) = path.split_at_checked(root.len())?;
    let same = if windows {
        head.eq_ignore_ascii_case(root)
    } else {
        head == root
    };
    (same && (rest.is_empty() || rest.starts_with('/'))).then(|| rest.trim_start_matches('/').to_owned())
}

/// The first of `names` that a file of the worktree at `root` has, by its place, with its path from the root. `cwd` is the
/// folder of the program.
pub fn locate(root: &str, cwd: Option<&str>, home: Option<&str>, names: &[String]) -> Option<(usize, String)> {
    let windows = cfg!(windows);
    let slashes = |text: &str| {
        if windows {
            text.replace('\\', "/")
        } else {
            text.to_owned()
        }
    };
    let from = cwd.and_then(|cwd| {
        under(windows, &slashes(root), &slashes(cwd)).or_else(|| {
            // One of them may go through a link. Windows is not asked: a folder can be another computer's.
            // whose-path: the folder of a program that runs there; not on Windows.
            let real = |path: &str| fs::canonicalize(path).ok()?.into_os_string().into_string().ok();
            (!windows).then(|| under(false, &real(root)?, &real(cwd)?)).flatten()
        })
    });
    let is_file = |rel: &String| Here::inside(root, rel).is_ok_and(|full| full.is_file());
    names.iter().enumerate().find_map(|(at, name)| {
        let folders = [from.as_deref(), Some("")];
        let mut paths = folders
            .iter()
            .flatten()
            .filter_map(|from| below(windows, root, from, home, name));
        paths.find(is_file).map(|path| (at, path))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_name_is_read_from_the_folder_it_stands_in() {
        let root = "/home/n/shop";
        for (from, name, path) in [
            ("", "src/a.rs", Some("src/a.rs")),
            ("src", "a.rs", Some("src/a.rs")),
            ("src", "./a.rs", Some("src/a.rs")),
            ("src/app", "../a.rs", Some("src/a.rs")),
            ("src", "/home/n/shop/b/c.rs", Some("b/c.rs")),
            ("src", "~/shop/c.rs", Some("c.rs")),
            // Out of the worktree, or the worktree itself.
            ("src", "../../a.rs", None),
            ("", "/home/n/shopping/a.rs", None),
            ("", "/etc/passwd", None),
            ("", "~/.ssh/id", None),
            ("", "/home/n/shop/", None),
            ("", ".", None),
        ] {
            let found = below(false, root, from, Some("/home/n"), name);
            assert_eq!(found.as_deref(), path, "{from} {name}");
        }
        assert_eq!(below(false, root, "", None, "~/a").as_deref(), Some("~/a"));
        assert_eq!(below(false, "/", "", None, "/etc/hosts").as_deref(), Some("etc/hosts"));
    }

    #[test]
    fn windows_paths_have_both_slashes_and_never_leave_for_a_share() {
        let root = r"C:\Dev\shop";
        for (from, name, path) in [
            ("src", "app\\a.rs", Some("src/app/a.rs")),
            ("src", "app/a.rs", Some("src/app/a.rs")),
            ("", r"c:\dev\shop\src\a.rs", Some("src/a.rs")),
            ("", "C:/Dev/shop/a.rs", Some("a.rs")),
            ("", r"D:\Dev\shop\a.rs", None),
            ("", r"\\server\share\a.rs", None),
            ("", "//server/share/a.rs", None),
            ("", "nul", None),
            ("", "a.rs:stream", None),
        ] {
            assert_eq!(below(true, root, from, None, name).as_deref(), path, "{from} {name}");
        }
    }

    #[test]
    fn only_a_file_that_is_there_is_found() {
        let dir = crate::agent::scratch::Scratch::new("locate");
        let root = dir.path().join("shop");
        fs::create_dir_all(root.join("src")).unwrap();
        for file in ["a.rs", "src/a.rs", "src/b.rs"] {
            fs::write(root.join(file), "").unwrap();
        }
        fs::write(dir.path().join("out.rs"), "").unwrap();
        let text = |path: &Path| path.to_str().unwrap().to_owned();
        let (root, cwd) = (text(&root), text(&root.join("src")));
        let find = |cwd: Option<&str>, names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            locate(&root, cwd, None, &names)
        };
        let found = |at, path: &str| Some((at, path.to_owned()));
        assert_eq!(find(Some(&cwd), &["a.rs"]), found(0, "src/a.rs"));
        assert_eq!(find(None, &["a.rs"]), found(0, "a.rs"));
        // An older output, from before `cd src`.
        assert_eq!(find(Some(&cwd), &["src/b.rs"]), found(0, "src/b.rs"));
        assert_eq!(find(Some(&cwd), &["none", "src", "b.rs"]), found(2, "src/b.rs"));
        assert_eq!(find(Some(&cwd), &["../../out.rs", "src", ""]), None);
        // The program is somewhere else.
        assert_eq!(find(Some("/"), &["b.rs", "src/b.rs"]), found(1, "src/b.rs"));
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&root, &link).unwrap();
            assert_eq!(find(Some(&text(&link.join("src"))), &["b.rs"]), found(0, "src/b.rs"));
        }
    }
}
