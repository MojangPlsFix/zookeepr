use std::collections::BTreeMap;

use super::*;

fn sorted<'a>(paths: &[&'a str]) -> Vec<&'a str> {
    let mut paths = paths.to_vec();
    paths.sort_by(|a, b| order(a, b));
    paths
}

/// The rows of the tree, `>` before a folder.
fn shown(paths: &[&str]) -> Vec<String> {
    let nodes = nest(paths);
    let line = |node: &Node| {
        let text = match &node.what {
            What::Folder { dir, outer, .. } => format!("> {}|{}", &dir[..*outer], &dir[*outer..]),
            What::File(at) => paths[*at].to_owned(),
        };
        format!("{}{text}", "  ".repeat(node.level))
    };
    nodes.iter().map(line).collect()
}

#[test]
fn folders_come_first_and_those_with_one_folder_alone_share_a_row() {
    let paths = sorted(&[
        "README.md",
        "docs/b.md",
        "app/src/vm/a.rs",
        "app/src/ui/z.rs",
        "app/src/ui/Files/c.rs",
    ]);
    assert_eq!(
        shown(&paths),
        [
            "> app|/src",
            "  > app/src/ui|",
            "    > app/src/ui/Files|",
            "      app/src/ui/Files/c.rs",
            "    app/src/ui/z.rs",
            "  > app/src/vm|",
            "    app/src/vm/a.rs",
            "> docs|",
            "  docs/b.md",
            "README.md",
        ]
    );
    // A file beside the folder: it holds more than that.
    assert_eq!(
        shown(&sorted(&["a/b/c/1", "a/b/2"])),
        ["> a|/b", "  > a/b/c|", "    a/b/c/1", "  a/b/2"]
    );
    assert_eq!(chain("a/b/c", 1).collect::<Vec<_>>(), ["a", "a/b", "a/b/c"]);
    assert_eq!(chain("a/b/c", 3).collect::<Vec<_>>(), ["a/b", "a/b/c"]);
}

/// As the core sorts a folder for the side `Files`.
#[test]
fn names_are_sorted_whatever_their_case() {
    assert_eq!(
        sorted(&["b", "B", "a", "Ä", "ä", "Zoo", "c/x", "C/x"]),
        ["C/x", "c/x", "a", "B", "b", "Zoo", "Ä", "ä"]
    );
}

#[test]
fn so_much_of_the_folder_is_shown_as_tells_a_file_from_others() {
    let paths = [
        "x/app/src/ui/mod.rs",
        "x/core/src/ui/mod.rs",
        "ui/mod.rs",
        "x/app/src/ui/one.rs",
        "docs/a.md",
        "a.md",
    ];
    let tails = tails(&paths);
    assert_eq!(tails, [3, 3, 1, 2, 1, 0]);
    let told: Vec<String> = paths.iter().zip(tails).map(|(path, count)| tail(path, count)).collect();
    assert_eq!(told, ["…/app/src/ui", "…/core/src/ui", "ui", "…/src/ui", "docs", ""]);
    assert_eq!(
        [1, 9].map(|count| tail(paths[0], count)),
        ["…/ui", "x/app/src/ui"],
        "less where there is no room"
    );
    // The same file, staged and changed again.
    assert_eq!(super::tails(&["a/b/c/x", "a/b/c/x"]), [2, 2]);
}

/// The plain model: a map of folders, walked.
#[derive(Default)]
struct Dir {
    dirs: BTreeMap<(String, String), Dir>,
    files: BTreeMap<(String, String), usize>,
}

impl Dir {
    fn add(&mut self, path: &str, at: usize) {
        let key = |name: &str| (name.to_lowercase(), name.to_owned());
        match path.split_once('/') {
            Some((dir, inside)) => self.dirs.entry(key(dir)).or_default().add(inside, at),
            None => _ = self.files.insert(key(path), at),
        }
    }

    fn walk(&self, before: &str, level: usize, rows: &mut Vec<(usize, String)>) {
        for ((_, name), mut dir) in &self.dirs {
            let mut whole = format!("{before}{name}");
            while dir.files.is_empty() && dir.dirs.len() == 1 {
                let ((_, name), only) = dir.dirs.first_key_value().expect("one");
                whole = format!("{whole}/{name}");
                dir = only;
            }
            rows.push((level, format!("{whole}/")));
            dir.walk(&format!("{whole}/"), level + 1, rows);
        }
        rows.extend(self.files.keys().map(|(_, name)| (level, format!("{before}{name}"))));
    }
}

/// Random paths of few names, so that folders and files share them: the tree is that of the plain model, every folder ends where
/// its files do, and the end of the folder that is shown is no other file's.
#[test]
fn the_tree_is_that_of_a_plain_model() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut roll = |sides: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % sides as u64) as usize
    };
    for round in 0..2_000 {
        let names = ["a", "B", "b", "src", "ü", "z.rs"];
        let mut paths: Vec<String> = (0..1 + roll(14))
            .map(|_| {
                let parts: Vec<&str> = (0..1 + roll(6)).map(|_| names[roll(names.len())]).collect();
                parts.join("/")
            })
            .collect();
        paths.sort();
        paths.dedup();
        // No file is a folder too.
        let all = paths.clone();
        paths.retain(|path| !all.iter().any(|other| other.starts_with(&format!("{path}/"))));
        let paths = sorted(&paths.iter().map(String::as_str).collect::<Vec<_>>());

        let mut model = Dir::default();
        for (at, path) in paths.iter().enumerate() {
            model.add(path, at);
        }
        let mut want = Vec::new();
        model.walk("", 0, &mut want);
        let nodes = nest(&paths);
        let got: Vec<(usize, String)> = nodes
            .iter()
            .map(|node| {
                let text = match &node.what {
                    What::Folder { dir, .. } => format!("{dir}/"),
                    What::File(at) => paths[*at].to_owned(),
                };
                (node.level, text)
            })
            .collect();
        assert_eq!(got, want, "round {round}: {paths:?}");
        for (at, node) in nodes.iter().enumerate() {
            let What::Folder { end, .. } = node.what else { continue };
            let inside = nodes[at + 1..]
                .iter()
                .take_while(|other| other.level > node.level)
                .count();
            assert_eq!(end, at + 1 + inside, "round {round}: {paths:?}");
        }

        let tails = tails(&paths);
        for (at, path) in paths.iter().enumerate() {
            let own = (super::super::tree::name(path), tail(path, tails[at]));
            let others = paths.iter().filter(|other| *other != path);
            let cut = own.1.strip_prefix('…');
            for other in others.filter(|other| super::super::tree::name(other) == own.0) {
                let fits = match cut {
                    Some(end) => parent(other).ends_with(end),
                    None => parent(other) == own.1,
                };
                assert!(!fits, "round {round}: {path} and {other} read {own:?}");
            }
        }
    }
}
