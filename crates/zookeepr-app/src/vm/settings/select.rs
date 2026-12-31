//! The select box of the settings page (AC-CONFIG-25): one value of a fixed list, chosen from a small list at its field
//! (`vm/pick_list.rs`).

use super::Act;

/// An entry of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    /// More about it, for a screen reader.
    pub about: Option<&'static str>,
    /// The value in force.
    pub chosen: bool,
    /// What choosing it asks for.
    pub act: Act,
}

/// The entry the open list starts at: the one in force.
pub fn start(choices: &[Choice]) -> usize {
    choices.iter().position(|choice| choice.chosen).unwrap_or(0)
}

/// The highest list; a longer one scrolls.
pub const LIST_MAX: f32 = 320.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_starts_at_the_one_in_force() {
        let choice = |chosen| Choice {
            label: "Owl".to_owned(),
            about: None,
            chosen,
            act: Act::Keep,
        };
        assert_eq!(start(&[choice(false), choice(true)]), 1);
        assert_eq!(start(&[choice(false)]), 0);
    }
}
