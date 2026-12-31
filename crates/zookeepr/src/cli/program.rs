//! `zookeepr program …`: the user's own programs, the `[[programs]]` of `config.toml`, asked of the app through the
//! caller's core (`app.ask`). Pure.

use std::path::Path;

use clap::Subcommand;
use zookeepr_proto::app_ask::AppOp;

use super::args::{Call, Plan, icon_path};
use super::env::ask;
use super::terminal::Style;

#[derive(Debug, Subcommand)]
pub enum ProgramCmd {
    /// Their names and looks, in the order of the menu; a command may hold a token and is not shown.
    List,
    /// Add one below the others; the user reads its command in the window.
    Add {
        /// As the menu shows it; `terminal new --program` takes it.
        name: String,
        #[command(flatten)]
        style: Style,
        /// The program and its arguments, after `--`. No shell reads them.
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Change the name, the command or the look of one; the user reads what it was.
    Edit {
        name: String,
        /// Its new name; a shortcut it has stays.
        #[arg(long = "name", value_name = "NEW", required_unless_present_any = ["icon", "color", "command"])]
        new_name: Option<String>,
        #[command(flatten)]
        style: Style,
        /// The new program and its arguments, after `--`.
        #[arg(last = true)]
        command: Option<Vec<String>>,
    },
    /// Take one out of the menu; a terminal it runs in stays.
    Remove { name: String },
}

/// The question for the command of the program `name`.
pub(super) fn command_of(name: String) -> Call {
    ask(AppOp::Program { name }, None)
}

pub(super) fn plan(cmd: ProgramCmd, cwd: &Path) -> Plan {
    let icon = |icon: Option<String>| icon.map(|icon| icon_path(icon, cwd));
    let op = match cmd {
        ProgramCmd::List => AppOp::ProgramList,
        ProgramCmd::Add { name, style, command } => AppOp::ProgramAdd {
            name,
            command,
            icon: icon(style.icon),
            color: style.color,
        },
        ProgramCmd::Edit {
            name,
            new_name,
            style,
            command,
        } => AppOp::ProgramEdit {
            name,
            new_name,
            command,
            icon: icon(style.icon),
            color: style.color,
        },
        ProgramCmd::Remove { name } => AppOp::ProgramRemove { name },
    };
    Plan::Wire(ask(op, None))
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use serde_json::json;

    use super::*;
    use crate::cli::args::{self, Cli};

    fn parse(argv: &str) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(["zookeepr", "program"].into_iter().chain(argv.split(' ')))
    }

    /// AC-CLI-70: each verb is one question, and a command is taken word for word behind `--`.
    #[test]
    fn program_verbs_ask_the_app() {
        for (argv, op) in [
            ("list", json!({"do": "program_list"})),
            (
                "add lazygit -- lazygit --name x -- y",
                json!({"do": "program_add", "name": "lazygit", "command": ["lazygit", "--name", "x", "--", "y"]}),
            ),
            (
                "edit lazygit --name Git",
                json!({"do": "program_edit", "name": "lazygit", "new_name": "Git"}),
            ),
            (
                "edit lazygit -- tig",
                json!({"do": "program_edit", "name": "lazygit", "command": ["tig"]}),
            ),
            (
                "edit lazygit --icon md-git --color none",
                json!({"do": "program_edit", "name": "lazygit", "icon": "md-git", "color": "none"}),
            ),
            (
                "add x --color teal --icon a.png -- y --icon z",
                json!({"do": "program_add", "name": "x", "command": ["y", "--icon", "z"], "icon": icon_path("a.png".to_owned(), Path::new("/w")), "color": "teal"}),
            ),
            ("remove lazygit", json!({"do": "program_remove", "name": "lazygit"})),
        ] {
            let Plan::Wire(call) = args::plan(parse(argv).expect(argv).noun, Path::new("/w")) else {
                panic!("{argv} asks nothing");
            };
            assert_eq!(call.params, json!({ "op": op }), "{argv}");
        }
        for argv in [
            "add",
            "add x",
            "add x lazygit",
            "add x --",
            "edit x",
            "edit x --",
            "remove",
            "list x",
        ] {
            assert!(parse(argv).is_err_and(|err| err.exit_code() == 2), "{argv}");
        }
    }
}
