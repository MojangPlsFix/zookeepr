//! What the end of the computer, the WSL VM, the distro or the login explains (Agent decision 2026-12-26). It ends a
//! PTY holder, its programs and the core in any order and may leave none of them the time for a word, so a core that
//! sees its holder go cannot know why. It notes the loss in `core.json` ([`Loss`]) with the login it happened in, and
//! what comes next tells: the system says that it stops, the next start finds another login, or the core is still there
//! [`SETTLE_MS`] later. Only the last two without another login make it an error. Pure; `ipc::ending` asks the system.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zookeepr_proto::errors::KeptError;

/// How long the core outlives a lost holder before the loss is an error, unless the system says by then that it ends.
pub const SETTLE_MS: u64 = 10_000;

/// `core.json`'s key for the losses nobody judged yet. An older build carries it along like every key it does not know.
const KEY: &str = "holder_losses";

/// The exit code Windows gives the programs it ends at a shutdown or a logout (`DBG_TERMINATE_PROCESS`).
const ENDED_BY_WINDOWS: i32 = 0x4001_0004;

/// The systemd unit a login's programs run in, by its cgroup: another login has another directory, also at the same path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    pub path: String,
    pub inode: u64,
}

/// A PTY holder that ended under a running core.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loss {
    /// What is kept if it was a crash.
    pub error: KeptError,
    /// The boot and login it ran in; empty when the system did not say.
    pub session: String,
    /// The holder's own login, which may end before the core's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<Unit>,
}

impl Loss {
    /// Whether the holder ended with its login: `session` is another one now, or its unit is gone (`unit_ended`).
    pub fn explained(&self, session: &str, unit_ended: impl FnOnce(&Unit) -> bool) -> bool {
        let known = !self.session.is_empty() && !session.is_empty();
        (known && self.session != session) || self.unit.as_ref().is_some_and(unit_ended)
    }
}

/// Adds `loss` to the keys `rest` of `core.json`.
pub fn note(rest: &mut Map<String, Value>, loss: &Loss) -> serde_json::Result<()> {
    let mut losses = take(rest);
    losses.push(loss.clone());
    rest.insert(KEY.to_owned(), serde_json::to_value(losses)?);
    Ok(())
}

/// Takes the noted losses out of the keys `rest` of `core.json`; an entry this build cannot read goes with them.
pub fn take(rest: &mut Map<String, Value>) -> Vec<Loss> {
    match rest.remove(KEY) {
        Some(Value::Array(losses)) => losses
            .into_iter()
            .filter_map(|loss| serde_json::from_value(loss).ok())
            .collect(),
        _ => Vec::new(),
    }
}

/// How long before the core is told to end a program may have ended for the same reason. The system tells them within
/// milliseconds, a busy one within more; nobody quits an agent and shuts the computer down this fast.
const TOGETHER_MS: u64 = 1000;

/// Whether a program that ended at `ended_ms` ended with the core, which was told to end at `told_ms`.
pub fn together(ended_ms: u64, told_ms: u64) -> bool {
    told_ms.saturating_sub(ended_ms) < TOGETHER_MS
}

/// Whether Windows ended the program that exited with `code` because the computer shuts down or the user logs out: its
/// terminal is lost, not exited, and comes back at the next start.
pub fn ended_by_windows(code: Option<i32>) -> bool {
    code == Some(ENDED_BY_WINDOWS)
}

/// The start of process 1, from `/proc/1/stat`: a WSL distro has its own, under one boot of the VM.
pub fn init_start(stat: &str) -> Option<&str> {
    // Field 22, counted behind the name, which may hold spaces.
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)
}

/// The cgroup path of the login a process with this `/proc/<pid>/cgroup` runs in: its user's manager or its session.
pub fn login_unit(cgroup: &str) -> Option<&str> {
    let login = |part: &str| {
        (part.starts_with("user@") && part.ends_with(".service"))
            || (part.starts_with("session-") && part.ends_with(".scope"))
    };
    cgroup
        .lines()
        .filter_map(|line| line.splitn(3, ':').nth(2))
        .find_map(|path| {
            let mut end = 0;
            path.split('/').find_map(|part| {
                end += part.len() + 1;
                login(part).then(|| &path[..end - 1])
            })
        })
}

/// Whether `answer`, what `systemctl is-system-running` printed, says that the manager asked stops everything.
pub fn stopping(answer: &str) -> bool {
    answer.trim() == "stopping"
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn loss(session: &str, unit: Option<Unit>) -> Loss {
        Loss {
            error: KeptError {
                message: "PTY holder lost: EOF".to_owned(),
                crash: false,
                place: String::new(),
                count: 1,
                first_ms: 5,
                last_ms: 5,
                build: "b".to_owned(),
                system: "s".to_owned(),
                shown: false,
            },
            session: session.to_owned(),
            unit,
        }
    }

    #[test]
    fn another_login_explains_a_lost_holder() {
        // AC-ERR-08: the next start decides by facts, and what is not known explains nothing.
        let never = |_: &Unit| -> bool { panic!("no unit was noted") };
        assert!(loss("boot-1 7", None).explained("boot-2 7", never), "a reboot");
        assert!(loss("boot-1 7", None).explained("boot-1 9", never), "another login");
        assert!(!loss("boot-1 7", None).explained("boot-1 7", never), "both crashed");
        assert!(!loss("", None).explained("boot-1 7", never));
        assert!(!loss("boot-1 7", None).explained("", never));
        let unit = Unit {
            path: "/user@7.service".to_owned(),
            inode: 40,
        };
        let there = loss("boot-1 7", Some(unit.clone()));
        assert!(there.explained("boot-1 7", |asked| *asked == unit), "its login ended");
        assert!(!there.explained("boot-1 7", |_| false));
    }

    #[test]
    fn losses_wait_in_core_json_until_they_are_taken() {
        let mut rest = json!({"settings": {"shell": "auto"}}).as_object().unwrap().clone();
        assert_eq!(take(&mut rest), []);
        let unit = Some(Unit {
            path: "/u".to_owned(),
            inode: 3,
        });
        let (first, second) = (loss("a", None), loss("b", unit));
        note(&mut rest, &first).unwrap();
        note(&mut rest, &second).unwrap();
        // One of a newer build, which this one cannot read, is no reason to lose the others.
        rest[KEY].as_array_mut().unwrap().insert(1, json!({"later": 1}));
        assert_eq!(take(&mut rest), [first, second]);
        assert_eq!(rest.keys().collect::<Vec<_>>(), ["settings"]);
        rest.insert(KEY.to_owned(), json!("damaged"));
        assert_eq!(take(&mut rest), []);
    }

    #[test]
    fn only_windows_own_code_says_that_windows_ended_a_program() {
        // AC-RESUME-42: what the user's PC gave an agent at the shutdown of 2026-12-25.
        assert!(ended_by_windows(Some(1_073_807_364)));
        for code in [None, Some(0), Some(1), Some(-1_073_741_510)] {
            assert!(!ended_by_windows(code), "{code:?}");
        }
    }

    #[test]
    fn what_ends_just_before_the_core_ends_with_it() {
        // AC-RESUME-43: 27 ms at the shutdown of 2026-12-25; a user's own quit comes first by more.
        assert!(together(5_000, 5_027) && together(5_000, 5_999));
        assert!(!together(5_000, 6_000));
        assert!(together(5_000, 4_990), "a clock set back in between");
    }

    #[test]
    fn the_start_of_process_1_is_read_behind_its_name() {
        let stat = "1 (init (x) y) S 0 1 1 0 -1 4194560 84 1 2 3 11 12 13 14 20 0 1 0 4711 22 23\n";
        assert_eq!(init_start(stat), Some("4711"));
        assert_eq!(init_start("1 (systemd) S 0"), None);
        assert_eq!(init_start(""), None);
    }

    #[test]
    fn the_login_of_a_process_is_its_manager_or_its_session() {
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/zookeepr-holder-1.service\n";
        assert_eq!(login_unit(app), Some("/user.slice/user-1000.slice/user@1000.service"));
        let ssh = "4:memory:/\n1:name=systemd:/user.slice/user-7.slice/session-3.scope\n0::/\n";
        assert_eq!(login_unit(ssh), Some("/user.slice/user-7.slice/session-3.scope"));
        for none in ["", "0::/\n", "0::/system.slice/user@x\n", "0::/x.service/session-1\n"] {
            assert_eq!(login_unit(none), None, "{none:?}");
        }
        assert_eq!(login_unit("0::/user/a.service\n"), None);
        assert_eq!(login_unit("0::/x-1.scope\n"), None);
    }

    #[test]
    fn a_manager_that_stops_says_so() {
        assert!(stopping("stopping\n"));
        for runs in ["running\n", "degraded\n", "offline\n", "maintenance\n", ""] {
            assert!(!stopping(runs), "{runs:?}");
        }
    }
}
