//! The Unix duplicate guard's process identity (PLAN §Core daemon, Risk 6c): a pid plus its start time, so a
//! reused pid is never mistaken for the old terminal's program.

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

/// The pid and start time of live process `pid`, read from `/proc` (Linux only; `None` elsewhere).
pub fn pid_start(pid: u32) -> Option<(u32, u64)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat_start(&stat).map(|start| (pid, start))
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
    fn own_process_has_a_start_time_on_linux() {
        let me = std::process::id();
        let own = pid_start(me);
        if cfg!(target_os = "linux") {
            let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
            assert_eq!(own, Some((me, stat_start(&stat).unwrap())));
        } else {
            assert_eq!(own, None);
        }
        assert_eq!(pid_start(u32::MAX), None);
    }
}
