//! The add-project step's paths (M2.U2, AC-STATE-24): the prefix sent to the environment a path would be added in
//! (the host routes it with `project_target`, M2.P7), how an answer reads in the typed spelling, and how an accepted
//! completion descends into its folder. Pure text: nothing here reaches a distro (D37).

/// A path completion as the field takes it to list the folder's children: with a trailing separator (`\\`
/// for a Windows path, else `/`).
pub fn descend(path: &str) -> String {
    if path.ends_with(['/', '\\']) {
        return path.to_owned();
    }
    let windows = path.contains('\\') && !path.contains('/');
    format!("{path}{}", if windows { '\\' } else { '/' })
}

/// The prefix to send for the typed `prefix` once the host routed it to `path` in its environment's spelling: a
/// routed prefix that lost the typed trailing separator gets `/` back, so the folder's children are listed.
pub fn routed_prefix(prefix: &str, path: String) -> String {
    if path != prefix && prefix.ends_with(['/', '\\']) && !path.ends_with('/') {
        return format!("{path}/");
    }
    path
}

/// A completion `answer` to the `routed` prefix as the user typed it (`typed`): unchanged when the prefix was sent
/// as typed, else the typed folder followed by the answer's last component (a share prefix `<share>\src\zo` answered
/// with `/src/zookeepr` gives `<share>\src\zookeepr`).
pub fn completion_answer(typed: &str, routed: &str, answer: &str) -> String {
    if typed == routed {
        return answer.to_owned();
    }
    let head = typed.rfind(['/', '\\']).map_or("", |at| &typed[..=at]);
    let name = answer.rsplit('/').next().unwrap_or(answer);
    format!("{head}{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descend_adds_the_path_style_separator() {
        assert_eq!(descend("/home/u"), "/home/u/");
        assert_eq!(descend("/home/u/"), "/home/u/");
        assert_eq!(descend("C:\\src"), "C:\\src\\");
        assert_eq!(descend("C:\\"), "C:\\");
        assert_eq!(descend("c:/src"), "c:/src/");
        assert_eq!(descend("/a\\b"), "/a\\b/");
    }

    #[test]
    fn a_routed_prefix_keeps_the_typed_trailing_separator() {
        assert_eq!(
            routed_prefix("/home/u/s", "/home/u/s".into()),
            "/home/u/s",
            "sent as typed"
        );
        assert_eq!(routed_prefix("/home/u/", "/home/u/".into()), "/home/u/");
        assert_eq!(
            routed_prefix(r"\\host\Ubuntu\home\", "/home".into()),
            "/home/",
            "children listed"
        );
        assert_eq!(routed_prefix("//host/Ubuntu/home/", "/home".into()), "/home/");
        assert_eq!(routed_prefix(r"\\host\Ubuntu\", "/".into()), "/");
        assert_eq!(
            routed_prefix(r"\\host\Ubuntu\home", "/home".into()),
            "/home",
            "no separator typed"
        );
    }

    #[test]
    fn answers_read_in_the_typed_spelling() {
        assert_eq!(completion_answer("/src/z", "/src/z", "/src/zoo"), "/src/zoo");
        assert_eq!(completion_answer("C:\\a\\b", "C:\\a\\b", "C:\\a\\bc"), "C:\\a\\bc");
        assert_eq!(
            completion_answer("\\\\host\\Ubuntu\\src\\zo", "/src/zo", "/src/zookeepr"),
            "\\\\host\\Ubuntu\\src\\zookeepr"
        );
        assert_eq!(
            completion_answer("//host/Ubuntu/src/", "/src/", "/src/a\\b"),
            "//host/Ubuntu/src/a\\b",
            "a Linux name may hold a backslash"
        );
        assert_eq!(completion_answer("x", "/y", "/y/z"), "z");
    }
}
