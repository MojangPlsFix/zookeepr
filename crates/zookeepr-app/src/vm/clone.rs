//! What the user reads about a repository that is cloned to become a project (user, 2026-12-28): how far it is, that it
//! failed, and that an older core cannot. The step it starts from is `vm/palette/clone.rs`.

use zookeepr_proto::clone::{CloneState, CloneStep};

use crate::vm::conn_state::RESTART_CORE;
use crate::vm::notice::{Notice, NoticeKind};

/// `copy.notice_cancel`.
pub const CANCEL: &str = "Cancel";
/// `copy.notice_clone_lost`.
const LOST: &str = "The core ended while it cloned {name}.";

/// A clone that made no project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub address: String,
    /// The repository's.
    pub name: String,
    /// What was typed for its folder, when that is what the fault is about: the address is fine then.
    pub folder: Option<String>,
    /// The core's sentence.
    pub message: String,
}

impl Failed {
    /// The core that cloned `name` is gone.
    pub fn lost(address: String, name: String) -> Failed {
        let message = LOST.replace("{name}", &name);
        Failed {
            address,
            name,
            folder: None,
            message,
        }
    }

    pub fn notice(&self) -> Notice {
        Notice::new(NoticeKind::Error, self.message.clone())
    }
}

/// `copy.notice_cloning`: how far `clone` is, with git's percentage of the step it is at.
pub fn progress(clone: &CloneState) -> String {
    let name = &clone.name;
    let step = match clone.step {
        CloneStep::Connecting | CloneStep::Unknown => None,
        CloneStep::Receiving => Some(""),
        CloneStep::Unpacking => Some(" unpacking"),
        CloneStep::Writing => Some(" writing files"),
    };
    match step.zip(clone.percent) {
        Some((step, percent)) => format!("Cloning {name},{step} {percent}%…"),
        None => format!("Cloning {name}…"),
    }
}

/// `copy.palette_clone_restart` or `copy.palette_clone_update`: what helps where the core is from before clones; `restart`:
/// a newer one is on offer.
pub fn older_core(restart: bool) -> String {
    if restart {
        format!("Click {RESTART_CORE} above the terminal, then add the address again.")
    } else {
        "It is older than this window. Update zookeepr there, or clone in a terminal and add the folder.".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn at(step: &str, percent: Option<u8>) -> String {
        let clone =
            json!({"op": "op_1", "name": "zoo", "address": "a", "path": "/zoo", "step": step, "percent": percent});
        progress(&serde_json::from_value(clone).expect("a clone"))
    }

    #[test]
    fn the_notice_names_the_step_that_starts_at_zero_again() {
        assert_eq!(at("connecting", None), "Cloning zoo…");
        assert_eq!(at("receiving", None), "Cloning zoo…");
        assert_eq!(at("receiving", Some(45)), "Cloning zoo, 45%…");
        assert_eq!(at("unpacking", Some(12)), "Cloning zoo, unpacking 12%…");
        assert_eq!(at("writing", Some(60)), "Cloning zoo, writing files 60%…");
        assert_eq!(at("a newer core's", Some(60)), "Cloning zoo…");
    }

    #[test]
    fn an_older_core_names_the_restart_only_where_it_is_on_offer() {
        assert!(older_core(true).contains("Click Restart core"));
        assert!(!older_core(false).contains("Restart core"));
    }
}
