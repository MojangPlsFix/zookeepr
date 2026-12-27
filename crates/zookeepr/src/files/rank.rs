//! Which files fit a typed text, the best first: a match in the name before one in the path, a whole text before
//! scattered letters, a short path before a long one. Pure.

/// Whether every character of `needle` stands in `text`, in that order.
fn scattered(text: &str, needle: &str) -> bool {
    let mut chars = text.chars();
    needle.chars().all(|wanted| chars.any(|c| c == wanted))
}

/// How well `path` fits the lower-case `needle`, smaller is better; `None` not at all.
fn fit(path: &str, needle: &str) -> Option<u8> {
    let path = path.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    Some(if name == needle {
        0
    } else if name.starts_with(needle) {
        1
    } else if name.contains(needle) {
        2
    } else if path.contains(needle) {
        3
    } else if scattered(name, needle) {
        4
    } else if scattered(&path, needle) {
        5
    } else {
        return None;
    })
}

/// The `paths` that fit `text`, the best first.
pub fn rank<'a>(paths: impl Iterator<Item = &'a str>, text: &str) -> Vec<&'a str> {
    let needle = text.to_lowercase();
    let mut found: Vec<(u8, &str)> = paths
        .filter_map(|path| fit(path, &needle).map(|fit| (fit, path)))
        .collect();
    found.sort_unstable_by_key(|&(fit, path)| (fit, path.len(), path));
    found.into_iter().map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_before_paths_and_short_before_long() {
        let paths = [
            "conn/readme.md",
            "src/ipc/conn.rs",
            "src/ipc/connection_pool.rs",
            "src/connect.rs",
            "src/reconnect.rs",
            "src/c_o_n_n.rs",
            "src/other.rs",
        ];
        assert_eq!(
            rank(paths.into_iter(), "Conn"),
            [
                "src/connect.rs",
                "src/ipc/conn.rs",
                "src/ipc/connection_pool.rs",
                "src/reconnect.rs",
                "conn/readme.md",
                "src/c_o_n_n.rs",
            ]
        );
        assert_eq!(rank(paths.into_iter(), "conn.rs")[0], "src/ipc/conn.rs", "a whole name");
        assert!(rank(paths.into_iter(), "zzz").is_empty());
    }
}
