//! The duplicate guard's process identity on Linux (PLAN §Core daemon, Risk 6c): a pid plus its start time, so a
//! reused pid is never mistaken for the old terminal's program. Reading it is `crate::pty::sys_pid_start`.

/// The start time (clock ticks after boot, field 22) in a Linux `/proc/<pid>/stat` line of a process that still
/// runs: a zombie (`Z`) or dead (`X`) one has none. The command name (field 2) may hold spaces and parentheses, so
/// fields are counted after its last `)`.
pub fn stat_start(stat: &str) -> Option<u64> {
    let mut fields = stat[stat.rfind(')')? + 1..].split_ascii_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

/// The parent pid (field 4) and start time of a live process in a `/proc/<pid>/stat` line.
pub fn stat_parent_start(stat: &str) -> Option<(u32, u64)> {
    let parent = stat[stat.rfind(')')? + 1..]
        .split_ascii_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((parent, stat_start(stat)?))
}

/// A live process of a `/proc/<pid>/stat` line: its name, parent, process group and session (fields 2, 4, 5 and 6).
pub fn stat_member(stat: &str) -> Option<(&str, [u32; 3])> {
    stat_start(stat)?;
    let (head, fields) = stat.rsplit_once(')')?;
    let (_, name) = head.split_once('(')?;
    let mut fields = fields
        .split_ascii_whitespace()
        .skip(1)
        .map_while(|field| field.parse().ok());
    Some((name, [fields.next()?, fields.next()?, fields.next()?]))
}

/// Whether the process of this `/proc/<pid>/status` text ignores `SIGHUP` (`nohup`), so the end of its terminal does not
/// end it.
pub fn status_ignores_hangup(status: &str) -> bool {
    let ignored = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
    ignored.is_some_and(|mask| u64::from_str_radix(mask.trim(), 16).is_ok_and(|mask| mask & 1 != 0))
}

/// The effective uid in a `/proc/<pid>/status` text (`Uid:` real, effective, saved, filesystem).
pub fn status_uid(status: &str) -> Option<&str> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_ascii_whitespace()
        .nth(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_time_is_field_22_counted_after_the_name() {
        let line =
            "4242 (a) b (c)) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10 18446744073709551615";
        assert_eq!(stat_start(line), Some(987_654));
        assert_eq!(stat_start("4242 (x) S 1 2 3"), None);
        assert_eq!(
            stat_start("no parens 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22"),
            None
        );
        assert_eq!(stat_start("1 (x) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 nope"), None);
        // An exited, unreaped child is gone.
        assert_eq!(stat_start(&line.replace(") S ", ") Z ")), None);
        assert_eq!(stat_start(&line.replace(") S ", ") X ")), None);
        assert_eq!(stat_start(&line.replace(") S ", ") R ")), Some(987_654));
    }

    #[test]
    fn parent_and_uid_come_from_their_fields() {
        let line = "4242 (a) b (c)) S 77 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10 18446744073709551615";
        assert_eq!(stat_parent_start(line), Some((77, 987_654)));
        assert_eq!(stat_parent_start(&line.replace(") S ", ") Z ")), None);
        assert_eq!(stat_parent_start("4242 (x) S nope 1"), None);
        assert_eq!(stat_parent_start("no parens"), None);
        let status = "Name:\tsh\nUid:\t1000\t1001\t1000\t1000\nGid:\t5\n";
        assert_eq!(status_uid(status), Some("1001"));
        assert_eq!(status_uid("Name:\tsh\n"), None);
        assert_eq!(status_uid("Uid:\t1000\n"), None);
        assert_eq!(stat_member(line), Some(("a) b (c)", [77, 4242, 4242])));
        assert_eq!(stat_member(&line.replace(") S ", ") Z ")), None);
        // `SIGHUP` is the lowest bit.
        for (mask, ignores) in [
            ("0000000000000001", true),
            ("0000000000001001", true),
            ("0000000000001002", false),
        ] {
            assert_eq!(status_ignores_hangup(&format!("SigIgn:\t{mask}\n")), ignores, "{mask}");
        }
        assert!(!status_ignores_hangup(status));
    }
}
