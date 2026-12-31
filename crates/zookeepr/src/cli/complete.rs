//! What `Tab` offers behind `zookeepr` in the shells of our terminals (AC-SHELL-20): the integration scripts ask
//! `zookeepr core complete =<typed so far> <words before>`, which walks the grammar itself, so it never falls behind it. It asks
//! no core. Where a name or a path of the user's is wanted it offers nothing, and the shell offers files.

use std::ffi::OsString;
use std::io::Write as _;

use clap::{Arg, Command, CommandFactory as _};

use super::args::Cli;

/// The verb behind `core`; hidden.
pub const VERB: &str = "complete";

/// A word that fits, with what it is for.
type Offer = (String, String);

/// Prints what fits, one a line: the word, a tab and what it is for.
pub fn run(args: &[OsString]) -> i32 {
    let words: Vec<String> = args.iter().map(|word| word.to_string_lossy().into_owned()).collect();
    let Some((typed, before)) = words.split_first() else {
        return 2;
    };
    let mut out = String::new();
    for (word, about) in offers(before, typed.strip_prefix('=').unwrap_or(typed)) {
        out.push_str(&format!("{word}\t{about}\n"));
    }
    i32::from(std::io::stdout().write_all(out.as_bytes()).is_err())
}

/// What fits behind the words `before`, beginning with `typed`.
fn offers(before: &[String], typed: &str) -> Vec<Offer> {
    let mut root = Cli::command();
    root.build();
    let mut at = &root;
    let mut wants: Option<&Arg> = None;
    let mut places = 0;
    for word in before {
        if wants.take().is_some() {
            continue;
        }
        if word == "--" {
            // A program and its arguments, or a text.
            return Vec::new();
        }
        if word.starts_with('-') {
            wants = option(at, word).filter(|arg| takes_value(arg) && !word.contains('='));
        } else if let Some(verb) = at.find_subcommand(word) {
            (at, places) = (verb, 0);
        } else {
            places += 1;
        }
    }
    let all = match wants {
        Some(arg) => values(arg),
        None if typed.starts_with('-') => options(at),
        None => {
            let place = at.get_positionals().nth(places).map(values);
            let verbs = at.get_subcommands().filter(|verb| !verb.is_hide_set());
            let verbs = verbs.map(|verb| (verb.get_name().to_owned(), first_line(verb.get_about())));
            verbs.chain(place.unwrap_or_default()).collect()
        }
    };
    all.into_iter().filter(|(word, _)| word.starts_with(typed)).collect()
}

fn takes_value(arg: &Arg) -> bool {
    arg.get_action().takes_values()
}

fn option<'a>(command: &'a Command, word: &str) -> Option<&'a Arg> {
    let name = word.split('=').next().unwrap_or(word);
    command.get_arguments().find(|arg| match name.strip_prefix("--") {
        Some(long) => arg.get_long() == Some(long),
        None => arg
            .get_short()
            .is_some_and(|short| name.strip_prefix('-') == Some(short.encode_utf8(&mut [0; 4]))),
    })
}

fn options(command: &Command) -> Vec<Offer> {
    let shown = command.get_arguments().filter(|arg| !arg.is_hide_set());
    shown
        .filter_map(|arg| Some((format!("--{}", arg.get_long()?), first_line(arg.get_help()))))
        .collect()
}

fn values(arg: &Arg) -> Vec<Offer> {
    let values = arg
        .get_possible_values()
        .into_iter()
        .filter(|value| !value.is_hide_set());
    values
        .map(|value| (value.get_name().to_owned(), first_line(value.get_help())))
        .collect()
}

fn first_line(text: Option<&clap::builder::StyledStr>) -> String {
    let text = text.map(ToString::to_string).unwrap_or_default();
    text.lines().next().unwrap_or_default().replace('\t', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        let mut words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let typed = words.pop().expect("one");
        offers(&words, &typed).into_iter().map(|(word, _)| word).collect()
    }

    #[test]
    fn the_grammar_says_what_fits() {
        // AC-SHELL-20
        assert_eq!(words("wor"), ["worktree"]);
        assert!(words("").contains(&"terminal".to_owned()));
        assert_eq!(words("terminal re"), ["read", "rename", "reopen"]);
        assert_eq!(words("terminal move x --work"), ["--worktree"]);
        assert_eq!(words("program "), ["list", "add", "edit", "remove"]);
        assert_eq!(words("program edit x --n"), ["--name"]);
        // A name of the user's, a program: the shell offers what it knows.
        for line in [
            "terminal move x --worktree ",
            "terminal new -- ",
            "program add x -- ",
            "project add ",
            "nope ",
        ] {
            assert!(words(line).is_empty() || line == "nope ", "{line}: {:?}", words(line));
        }
        assert!(words("nope ").contains(&"terminal".to_owned()));
        // Nothing hidden is offered.
        assert!(!words("core ").iter().any(|word| word == VERB || word == "serve"));
        let (_, about) = offers(&[], "status").remove(0);
        assert!(about.contains("The core") && !about.contains('\n'), "{about}");
    }

    #[test]
    fn a_fixed_choice_is_offered_as_such() {
        let words = words("agent wait x --until ");
        assert_eq!(words, ["turn-end"]);
    }
}
