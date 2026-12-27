//! The line over the terminal that says a message waits for what the user is typing (`TerminalInfo::held`): who sent
//! it, so that he knows to send or clear his line. It goes once the message was delivered or given up.

use crate::vm::tabs::short_name;

/// The longest sender's name shown.
const NAME_MAX_CHARS: usize = 24;

/// What the line says for the senders `held`; `None` when nothing waits.
pub fn text(held: &[String]) -> Option<String> {
    let name = |name: &String| short_name(name, NAME_MAX_CHARS);
    match held {
        [] => None,
        [one] => Some(format!("A message from {} waits for your line", name(one))),
        [first, more @ ..] => Some(format!(
            "{} messages wait for your line, the first from {}",
            more.len() + 1,
            name(first)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_names_who_waits_and_counts_more() {
        let held = |names: &[&str]| text(&names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());
        assert_eq!(held(&[]), None);
        assert_eq!(
            held(&["claude"]).as_deref(),
            Some("A message from claude waits for your line")
        );
        assert_eq!(
            held(&["claude", "codex"]).as_deref(),
            Some("2 messages wait for your line, the first from claude")
        );
    }
}
