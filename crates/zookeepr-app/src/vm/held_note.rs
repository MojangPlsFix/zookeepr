//! The line over the terminal that says a message waits for what the user is typing (`TerminalInfo::held`): who sent
//! it, where it waits, and the one thing he can do about it. It goes once the message was delivered or given up.

use zookeepr_proto::msg::TerminalInfo;

use crate::vm::tabs::short_name;

/// The longest sender's or tab's name shown.
const NAME_MAX_CHARS: usize = 24;
/// Lets the messages into the tab he looks at: only he knows that nothing of his is in its input.
pub const SEND: &str = "My line is empty: send it";
/// Brings the tab where one waits.
pub const SHOW: &str = "Show it";

/// A terminal where messages wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The index of its environment.
    pub env: usize,
    pub terminal: String,
    pub text: String,
    /// It is the one on screen.
    pub here: bool,
}

/// The note to show: for the terminal on screen (`shown`: its environment and id) before any other of `envs`, the
/// terminals of each environment. `None` when nothing waits.
pub fn note<'a>(envs: impl Iterator<Item = &'a [TerminalInfo]>, shown: Option<(usize, &str)>) -> Option<Note> {
    let mut first = None;
    for (env, terminals) in envs.enumerate() {
        for info in terminals.iter().filter(|info| !info.held.is_empty()) {
            let here = shown == Some((env, info.id.as_str()));
            if here || first.is_none() {
                first = Some((env, info, here));
            }
            if here {
                break;
            }
        }
    }
    first.map(|(env, info, here)| Note {
        env,
        terminal: info.id.as_str().to_owned(),
        text: text(&info.held, (!here).then_some(info.title.as_str())),
        here,
    })
}

/// What the line says for the senders `held` (one at least), `tab` naming a terminal that is not on screen.
fn text(held: &[String], tab: Option<&str>) -> String {
    let short = |name: &str| short_name(name, NAME_MAX_CHARS);
    let place = tab.map_or_else(String::new, |tab| format!(" in {}", short(tab)));
    let from = held.first().map(|name| short(name)).unwrap_or_default();
    match held.len() {
        0 | 1 => format!("A message from {from} waits for your line{place}"),
        more => format!("{more} messages wait for your line{place}, the first from {from}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_names_who_waits_and_counts_more() {
        let held = |names: &[&str], tab| text(&names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>(), tab);
        assert_eq!(held(&["claude"], None), "A message from claude waits for your line");
        assert_eq!(
            held(&["claude", "codex"], None),
            "2 messages wait for your line, the first from claude"
        );
        assert_eq!(
            held(&["claude"], Some("build")),
            "A message from claude waits for your line in build"
        );
    }
}
