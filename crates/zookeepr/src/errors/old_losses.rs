//! Up to alpha 5 a core kept every lost PTY holder as an error, also where the holder had only drained after an update
//! or systemd had ended both for a shutdown. The log of that core still tells those from a crash. Pure.

use zookeepr_proto::errors::KeptError;

use super::log_lines::{Record, records};

/// How those errors begin.
const LOST: &str = "PTY holder lost: ";
/// Their line in the log.
const LOST_LINE: &str = " PTY holder lost holder=";
/// The core was told to end by a signal, which only the system's stop sends it.
const SIGNALLED: &str = " core serve draining kind=Signal";
/// How soon after the holder the same stop ends the core.
const TOGETHER_MS: u64 = 2000;

pub fn is_loss(error: &KeptError) -> bool {
    error.message.starts_with(LOST)
}

/// Whether `log` says of every loss counted in `error` that it was none: a holder told to drain ended with no terminal
/// left, or the stop that ended it ended the core too. One the log no longer has, or says nothing about, may be a crash.
pub fn explained(log: &str, error: &KeptError) -> bool {
    let records = records(log);
    let mut known = 0;
    for (i, record) in records.iter().enumerate() {
        let Some(at) = record
            .at_ms
            .filter(|_| record.is_error() && record.line.contains(LOST_LINE))
        else {
            continue;
        };
        if at + 1 < error.first_ms || at > error.last_ms {
            continue;
        }
        if !drained(&records[..i], record.line) && !stopped(&records[i..], at) {
            return false;
        }
        known += 1;
    }
    known == error.count
}

fn drained(before: &[Record<'_>], line: &str) -> bool {
    let holder = line.split_whitespace().find(|word| word.starts_with("holder="));
    line.ends_with(" terminals=0")
        && holder.is_some_and(|holder| {
            before
                .iter()
                .any(|it| it.line.contains("holder drains: ") && it.line.split_whitespace().any(|word| word == holder))
        })
}

fn stopped(from: &[Record<'_>], at: u64) -> bool {
    from.iter()
        .take_while(|it| it.at_ms.is_none_or(|then| then <= at + TOGETHER_MS))
        .any(|it| it.line.contains(SIGNALLED))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The logs of 2026-12-25, shortened: the PC was shut down.
    const WINDOWS: &str = "\
2026-12-24T22:55:09.492765Z  INFO main zookeepr::ipc::holder::link: holder drains: it takes no new terminals holder=ad542b build=0.1.0-alpha.4+56d11fe3
2026-12-25T21:14:46.010723Z ERROR zk-hold-ad542b zookeepr::ipc::holder::link: PTY holder lost holder=ad542b build=0.1.0-alpha.4+56d11fe3 ended=An existing connection was forcibly closed by the remote host. (os error 10054) terminals=0
2026-12-26T08:07:12.905391Z  INFO main zookeepr::ipc::daemon: core serve started pid=22788 class=Reboot
";
    const WSL: &str = "\
2026-12-25T21:14:50.006493Z ERROR zk-hold-7a0806 zookeepr::ipc::holder::link: PTY holder lost holder=7a0806 build=0.1.0-alpha.4+a18c8c44 ended=EOF terminals=5
2026-12-25T21:14:50.033816Z  INFO           main zookeepr::ipc::daemon: core serve draining kind=Signal
";
    /// When the user's `errors.json` has the two.
    const WINDOWS_MS: u64 = 1_798_233_286_011;
    const WSL_MS: u64 = 1_798_233_290_006;

    fn kept(first_ms: u64, last_ms: u64, count: u64) -> KeptError {
        KeptError {
            message: "PTY holder lost: EOF".to_owned(),
            crash: false,
            place: "crates/zookeepr/src/ipc/holder/link.rs:580".to_owned(),
            count,
            first_ms,
            last_ms,
            build: "0.1.0-alpha.5+cbd4895d".to_owned(),
            system: "WSL (x86_64)".to_owned(),
            shown: false,
        }
    }

    #[test]
    fn the_log_tells_a_shutdown_and_a_drained_holder_from_a_crash() {
        // AC-ERR-09.
        let once = |ms| kept(ms, ms, 1);
        assert!(explained(WINDOWS, &once(WINDOWS_MS)));
        assert!(explained(WSL, &once(WSL_MS)));
        let both = format!("{WINDOWS}{WSL}");
        assert!(explained(&both, &kept(WINDOWS_MS, WSL_MS, 2)));
        assert!(!explained(&both, &kept(WINDOWS_MS, WSL_MS, 3)), "the log lacks one");
        assert!(!explained("", &once(WSL_MS)));
        assert!(
            !explained(WSL, &once(WSL_MS + 60_000)),
            "another loss than the one in the log"
        );
        assert!(!explained(WSL, &once(WSL_MS - 60_000)));
    }

    #[test]
    fn what_the_log_does_not_explain_stays() {
        // AC-ERR-09.
        for (log, from, to, ms) in [
            (WINDOWS, "terminals=0", "terminals=1", WINDOWS_MS),
            (
                WINDOWS,
                "terminals holder=ad542b",
                "terminals holder=ad542c",
                WINDOWS_MS,
            ),
            (WINDOWS, "holder drains: ", "took over a holder ", WINDOWS_MS),
            (WSL, "kind=Signal", "kind=Restart", WSL_MS),
            (WSL, "21:14:50.033816Z", "21:14:52.033816Z", WSL_MS),
            // This build's own loss, which it judged: a warning in the log.
            (WSL, "ERROR", " WARN", WSL_MS),
        ] {
            let changed = log.replacen(from, to, 1);
            assert_ne!(changed, log, "{from}");
            assert!(!explained(&changed, &kept(ms, ms, 1)), "{from} -> {to}");
        }
        let crash = WSL.replace("Signal", "Restart").replace("7a0806", "7a0807");
        assert!(
            !explained(&format!("{crash}{WSL}"), &kept(WSL_MS, WSL_MS, 1)),
            "one of two is a crash"
        );
    }

    #[test]
    fn only_a_lost_holder_is_asked_about() {
        assert!(is_loss(&kept(1, 1, 1)));
        let mut other = kept(1, 1, 1);
        other.message = "cannot record the exit".to_owned();
        assert!(!is_loss(&other));
    }
}
