//! `zookeepr config …`: the app's settings, asked of the app through the caller's core (`app.ask`). Pure.

use clap::Subcommand;
use zookeepr_proto::app_ask::AppOp;

use super::args::Plan;
use super::env::ask;

#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    /// List the settings with value, default and what each takes; the shortcuts only with `keys`.
    List {
        /// Only those whose key starts with this: terminal, usage, keys, …
        section: Option<String>,
    },
    /// One setting, by its key in config.toml: terminal.font_size, keys.tab.new.
    Get { key: String },
    /// Change a setting; the user reads in the window what it was.
    Set {
        key: String,
        /// As in config.toml; a word needs no quotes.
        #[arg(allow_hyphen_values = true)]
        value: String,
    },
    /// Bring a setting's default back.
    Reset { key: String },
}

pub(super) fn plan(cmd: ConfigCmd) -> Plan {
    let op = match cmd {
        ConfigCmd::List { section } => AppOp::ConfigList { section },
        ConfigCmd::Get { key } => AppOp::ConfigGet { key },
        ConfigCmd::Set { key, value } => AppOp::ConfigSet { key, value },
        ConfigCmd::Reset { key } => AppOp::ConfigReset { key },
    };
    Plan::Wire(ask(op, None))
}
