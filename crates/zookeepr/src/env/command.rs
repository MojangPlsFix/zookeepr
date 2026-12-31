//! Whether the user's other terminals find the `zookeepr` that the app put here (docs/DECISIONS.md "`zookeepr` in every
//! terminal"). The app links it as `~/.local/bin/zookeepr` in a distro and on a server, and changes no file of a shell;
//! where the login shell does not look there, the core says so and the app tells the user once.

use std::path::Path;

/// The link the app makes, and what it leads to, below the home folder.
const LINK: &str = ".local/bin/zookeepr";
const PROGRAM: &str = ".local/share/zookeepr/bin/zookeepr";

/// Whether the app's link is in `home` and no folder of the login shell's `path` has a `zookeepr`.
pub fn hidden(home: &Path, path: &str) -> bool {
    std::fs::read_link(home.join(LINK)).is_ok_and(|to| to == home.join(PROGRAM))
        && !std::env::split_paths(path).any(|dir| dir.join("zookeepr").is_file())
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::agent::scratch::Scratch;

    #[test]
    fn only_a_link_of_the_app_that_no_folder_offers_is_hidden() {
        let temp = Scratch::new("command");
        let home = temp.path();
        let bin = home.join(".local/bin");
        let other = home.join("other");
        for dir in [&bin, &other, &home.join(".local/share/zookeepr/bin")] {
            fs::create_dir_all(dir).unwrap();
        }
        let far = format!("/nowhere:{}", other.display());
        assert!(!hidden(home, &far), "no link: an installer or the user left it out");

        fs::write(home.join(PROGRAM), "").unwrap();
        symlink(home.join(PROGRAM), home.join(LINK)).unwrap();
        assert!(hidden(home, &far));
        assert!(!hidden(home, &format!("{far}:{}", bin.display())));

        fs::write(other.join("zookeepr"), "").unwrap();
        assert!(!hidden(home, &far), "another folder has one");
        fs::remove_file(other.join("zookeepr")).unwrap();

        fs::remove_file(home.join(LINK)).unwrap();
        fs::write(home.join(LINK), "the user's own").unwrap();
        assert!(!hidden(home, &far));
    }
}
