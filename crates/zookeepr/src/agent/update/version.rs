//! The version of a harness, read out of what its `--version` prints or its publisher answers.

pub use zookeepr_proto::release::Version as Release;

/// The first version in `text`: `2.1.295 (Claude Code)`, `codex-cli 0.163.0`, `rust-v0.179.0`. Build metadata does not
/// count.
pub fn find(text: &str) -> Option<Release> {
    let bytes = text.as_bytes();
    (0..bytes.len())
        .filter(|&at| bytes[at].is_ascii_digit())
        .filter(|&at| at == 0 || !(bytes[at - 1].is_ascii_digit() || bytes[at - 1] == b'.'))
        .find_map(|at| {
            let rest = &text[at..];
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-')));
            Release::parse(rest[..end.unwrap_or(rest.len())].trim_end_matches('.'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> Option<String> {
        find(text).map(|release| release.to_string())
    }

    #[test]
    fn the_version_is_found_in_what_the_harnesses_print() {
        for (text, want) in [
            ("2.1.295 (Claude Code)", "2.1.295"),
            ("codex-cli 0.163.0\n", "0.163.0"),
            ("opencode v2.6.7\n", "2.6.7"),
            ("rust-v0.179.0", "0.179.0"),
            ("omp/19.4.11-canary.1 linux", "19.4.11-canary.1"),
            ("0.180.0-alpha.12.1", "0.180.0-alpha.12.1"),
            ("1.2.3+build.7", "1.2.3"),
            ("version 1.2.3.", "1.2.3"),
            ("node 22, pi 1.11.0", "1.11.0"),
        ] {
            assert_eq!(shown(text).as_deref(), Some(want), "{text}");
        }
        let longest = format!("1.2.3-{}", "a".repeat(64));
        assert_eq!(shown(&longest).as_ref(), Some(&longest));
        let long = format!("1.2.3-{}", "a".repeat(65));
        for text in [
            "",
            "unknown",
            "1.2",
            "v2",
            "1.2.",
            "99999999999.1.1",
            "99999999999.1.2.3",
            "1.2.3-",
            "<html>",
            &long,
        ] {
            assert_eq!(shown(text), None, "{text}");
        }
    }
}
