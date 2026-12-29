//! `zookeepr env …`: the environments the app shows, asked of the app through the caller's core (`app.ask`). Pure.

use std::path::Path;

use clap::builder::RangedU64ValueParser;
use clap::{ArgGroup, Args, Subcommand};
use zookeepr_proto::app_ask::{APP_ASK, ASK_TIMEOUT_MAX_S, AppAsk, AppOp};

use super::args::{Call, Plan, Style, WAIT_TIMEOUT_S, icon_path, to_value};

/// `--timeout`, for what waits for a server.
#[derive(Debug, Args)]
pub struct Limit {
    /// Seconds before giving up waiting (at most 600); what was begun goes on.
    #[arg(long, value_parser = RangedU64ValueParser::<u64>::new().range(1..=ASK_TIMEOUT_MAX_S), default_value_t = WAIT_TIMEOUT_S)]
    pub timeout: u64,
}

#[derive(Debug, Subcommand)]
pub enum EnvCmd {
    /// List the environments of the app: this computer, WSL distros and servers, the hidden ones last, then the distros that the
    /// user has not added.
    List,
    /// Add a server over SSH (Linux, or a Windows PC from the app on Windows) and connect it. Whether zookeepr may be set up there, a password and a new fingerprint are the user's to answer.
    Add {
        /// user@server, with :port if needed, or a name from ~/.ssh/config.
        address: String,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        limit: Limit,
    },
    /// Change an environment's name, icon or colour, or a server's address.
    #[command(group(ArgGroup::new("change").args(["name", "icon", "color", "address"]).required(true).multiple(true)))]
    Edit {
        env: String,
        /// An empty name brings the default back.
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        style: Style,
        #[arg(long)]
        address: Option<String>,
    },
    /// Take a server or a WSL distro out of the app; what runs there goes on unless --uninstall. Only the user adds a distro again.
    Remove {
        env: String,
        /// Servers only: stop everything of zookeepr there and take it off the server first.
        #[arg(long)]
        uninstall: bool,
        /// Also while terminals run there.
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        limit: Limit,
    },
    /// Connect a server, without a question.
    Connect {
        env: String,
        #[command(flatten)]
        limit: Limit,
    },
    /// End the connection to a server; what runs there goes on.
    Disconnect {
        env: String,
        /// Also where running terminals end with the connection.
        #[arg(long)]
        force: bool,
    },
    /// Show a hidden environment again.
    Show { env: String },
    /// Hide an environment; it is not connected meanwhile.
    Hide {
        env: String,
        /// Also where running terminals end with the connection.
        #[arg(long)]
        force: bool,
    },
    /// Move an environment to another place.
    Move {
        env: String,
        /// The place from the top, 0 first (`order` of env list).
        order: u32,
    },
}

/// The question about the user's own program `name`.
pub(super) fn program(name: String) -> Call {
    ask(AppOp::Program { name }, None)
}

/// How long `update check` waits, in seconds: longer than the check may take.
const CHECK_TIMEOUT_S: u64 = 60;

/// `update check`.
pub(super) fn update_check() -> Plan {
    Plan::Wire(ask(AppOp::UpdateCheck, Some(CHECK_TIMEOUT_S)))
}

pub(super) fn ask(op: AppOp, timeout_s: Option<u64>) -> Call {
    Call {
        method: APP_ASK,
        params: to_value(&AppAsk { op, timeout_s }),
    }
}

pub(super) fn plan(cmd: EnvCmd, cwd: &Path) -> Plan {
    let (op, timeout_s) = match cmd {
        EnvCmd::List => (AppOp::EnvList, None),
        EnvCmd::Add { address, name, limit } => (AppOp::EnvAdd { address, name }, Some(limit.timeout)),
        EnvCmd::Edit {
            env,
            name,
            style: Style { icon, color },
            address,
        } => {
            let icon = icon.map(|icon| icon_path(icon, cwd));
            (
                AppOp::EnvEdit {
                    env,
                    name,
                    icon,
                    color,
                    address,
                },
                None,
            )
        }
        EnvCmd::Remove {
            env,
            uninstall,
            force,
            limit,
        } => {
            let op = AppOp::EnvRemove { env, uninstall, force };
            (op, uninstall.then_some(limit.timeout))
        }
        EnvCmd::Connect { env, limit } => (AppOp::EnvConnect { env }, Some(limit.timeout)),
        EnvCmd::Disconnect { env, force } => (AppOp::EnvDisconnect { env, force }, None),
        EnvCmd::Show { env } => {
            let (shown, force) = (true, false);
            (AppOp::EnvShow { env, shown, force }, None)
        }
        EnvCmd::Hide { env, force } => {
            let shown = false;
            (AppOp::EnvShow { env, shown, force }, None)
        }
        EnvCmd::Move { env, order } => (AppOp::EnvMove { env, order }, None),
    };
    Plan::Wire(ask(op, timeout_s))
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use serde_json::{Value, json};

    use super::*;
    use crate::cli::args::{self, Cli};

    fn planned(argv: &str) -> Plan {
        let argv = std::iter::once("zookeepr").chain(argv.split(' '));
        let cli = Cli::try_parse_from(argv).unwrap_or_else(|err| panic!("{err}"));
        args::plan(cli.noun, Path::new("/w"))
    }

    fn asked(argv: &str) -> Value {
        match planned(argv) {
            Plan::Wire(Call {
                method: APP_ASK,
                params,
            }) => params,
            other => panic!("{argv} planned {other:?}"),
        }
    }

    #[test]
    fn env_verbs_ask_the_app() {
        for (argv, op, timeout) in [
            ("env list", json!({"do": "env_list"}), None),
            (
                "env add dev@box --name Box",
                json!({"do": "env_add", "address": "dev@box", "name": "Box"}),
                Some(110),
            ),
            (
                "env edit ssh:box --color teal --icon md-owl --address dev@new",
                json!({"do": "env_edit", "env": "ssh:box", "color": "teal", "icon": "md-owl", "address": "dev@new"}),
                None,
            ),
            (
                "env remove box",
                json!({"do": "env_remove", "env": "box", "uninstall": false, "force": false}),
                None,
            ),
            (
                "env remove box --uninstall --force --timeout 9",
                json!({"do": "env_remove", "env": "box", "uninstall": true, "force": true}),
                Some(9),
            ),
            (
                "env connect box --timeout 600",
                json!({"do": "env_connect", "env": "box"}),
                Some(600),
            ),
            (
                "env disconnect box --force",
                json!({"do": "env_disconnect", "env": "box", "force": true}),
                None,
            ),
            (
                "env show box",
                json!({"do": "env_show", "env": "box", "shown": true, "force": false}),
                None,
            ),
            (
                "env hide box --force",
                json!({"do": "env_show", "env": "box", "shown": false, "force": true}),
                None,
            ),
            ("update check", json!({"do": "update_check"}), Some(60)),
            ("config list", json!({"do": "config_list"}), None),
            (
                "config list keys",
                json!({"do": "config_list", "section": "keys"}),
                None,
            ),
            (
                "config get log.level",
                json!({"do": "config_get", "key": "log.level"}),
                None,
            ),
            (
                "config set terminal.font_size -1",
                json!({"do": "config_set", "key": "terminal.font_size", "value": "-1"}),
                None,
            ),
            (
                "config reset keys.tab.new",
                json!({"do": "config_reset", "key": "keys.tab.new"}),
                None,
            ),
            (
                "env move box 2",
                json!({"do": "env_move", "env": "box", "order": 2}),
                None,
            ),
        ] {
            let mut params = json!({ "op": op });
            if let Some(timeout) = timeout {
                params["timeout_s"] = timeout.into();
            }
            assert_eq!(asked(argv), params, "{argv}");
        }
    }

    #[test]
    fn a_picture_is_named_from_the_callers_folder() {
        let icon = asked("env edit box --icon box.png")["op"]["icon"].clone();
        assert_eq!(
            Path::new(icon.as_str().expect("a text")),
            Path::new("/w").join("box.png")
        );
    }

    #[test]
    fn what_asks_for_nothing_or_waits_for_ever_is_a_usage_error() {
        for argv in [
            "env",
            "env edit box",
            "env add",
            "env add dev@box --timeout 0",
            "env add dev@box --timeout 601",
            "env move box up",
            "env rename box x",
            "update",
            "update install",
            "config",
            "config set terminal.font_size",
            "terminal new --program lazygit -- sh",
        ] {
            let argv = std::iter::once("zookeepr").chain(argv.split(' '));
            assert_eq!(
                Cli::try_parse_from(argv.clone()).unwrap_err().exit_code(),
                2,
                "{argv:?}"
            );
        }
    }

    /// A program of the user's is looked up first; the terminal is made as without it.
    #[test]
    fn a_users_program_is_asked_for_by_its_name() {
        let Plan::Program { ask, new } = planned("terminal new --program lazygit --title Git") else {
            panic!("a program");
        };
        assert_eq!(ask.params, json!({"op": {"do": "program", "name": "lazygit"}}));
        let Plan::Wire(plain) = planned("terminal new --title Git") else {
            panic!("a terminal");
        };
        assert_eq!(new, plain);
    }
}
