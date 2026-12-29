//! That the user's other terminals in a distro or on a server do not find the `zookeepr` the app put there, told once for
//! each (docs/DECISIONS.md "`zookeepr` in every terminal"). This computer's installer says it itself.

use super::notice::{Notice, NoticeKind};

/// `welcome.warnings` / `core` event code (`zookeepr`, `core/info.rs`: `COMMAND_HIDDEN`).
pub const CODE: &str = "command_hidden";

/// `copy.command_hidden`.
const TEXT: &str =
    "To use zookeepr in other terminals on {name}, add ~/.local/bin to the PATH in your shell's settings.";

pub fn notice(name: &str) -> Notice {
    Notice::new(NoticeKind::Info, TEXT.replace("{name}", name))
}
