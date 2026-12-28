//! The line over the terminal that says a message waits for what the user is typing (`TerminalInfo::held`): who sent
//! it, where it waits, and the one thing he can do about it. It goes once the message was delivered or given up.

use zookeepr_proto::msg::TerminalInfo;

use crate::vm::tabs::short_name;

/// So long after the button came under the pointer a click was meant for what stood there before.
pub const SETTLE_MS: u64 = 500;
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
    /// Who sent the messages, the first one first.
    held: Vec<String>,
    title: String,
    /// Another terminal has that title too.
    twin: bool,
    /// It is the one on screen.
    pub here: bool,
}

/// The note to show: for the terminal on screen (`shown`: its environment and id) before any other of `envs`, the
/// terminals of each connected environment, `None` for the others: nobody knows what waits there. `None` when nothing
/// waits.
pub fn note<'a>(
    envs: impl Iterator<Item = Option<&'a [TerminalInfo]>> + Clone,
    shown: Option<(usize, &str)>,
) -> Option<Note> {
    let mut first = None;
    let known = || envs.clone().enumerate().filter_map(|(env, of)| Some((env, of?)));
    for (env, terminals) in known() {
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
        held: info.held.clone(),
        title: info.title.clone(),
        twin: known()
            .flat_map(|(at, terminals)| terminals.iter().map(move |other| (at, other)))
            .any(|(at, other)| other.title == info.title && (at, &other.id) != (env, &info.id)),
        here,
    })
}

impl Note {
    /// What the line says. `place` names where the terminal is, as ` on Build box`: said when its title alone does not.
    pub fn text(&self, place: impl FnOnce() -> Option<String>) -> String {
        let place = self.twin.then(place).flatten().unwrap_or_default();
        text(&self.held, (!self.here).then_some((&self.title, &place)))
    }
}

/// What the line says for the senders `held` (one at least), `tab` naming a terminal that is not on screen and its place.
fn text(held: &[String], tab: Option<(&str, &str)>) -> String {
    let short = |name: &str| short_name(name, NAME_MAX_CHARS);
    let place = tab.map_or_else(String::new, |(tab, place)| format!(" in {}{place}", short(tab)));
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
            held(&["claude"], Some(("build", " on Build box"))),
            "A message from claude waits for your line in build on Build box"
        );
    }

    fn terminal(id: &str, title: &str, held: &[&str]) -> TerminalInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": title, "env": "e", "cwd": "/w", "kind": "shell", "running": true,
            "persistence": "durable", "held": held
        }))
        .expect("a terminal")
    }

    /// Two tabs of one name: which one it is. One name alone needs no place.
    #[test]
    fn it_says_where_a_tab_is_that_is_not_the_only_one_of_its_name() {
        let (mine, server) = (
            [terminal("t_00000001", "zsh", &[])],
            [terminal("t_00000002", "zsh", &["claude"])],
        );
        let envs = [Some(&mine[..]), Some(&server[..])];
        let place = || Some(" on Build box".to_owned());
        let of = |envs: [Option<&[TerminalInfo]>; 2]| {
            note(envs.into_iter(), Some((0, "t_00000001"))).map(|note| note.text(place))
        };
        let said = "A message from claude waits for your line in zsh";
        assert_eq!(of(envs), Some(format!("{said} on Build box")));
        let vim = [terminal("t_00000001", "vim", &[])];
        assert_eq!(of([Some(&vim), Some(&server)]).as_deref(), Some(said));
        assert_eq!(of([Some(&mine), None]), None, "a server that is gone");
    }
}
