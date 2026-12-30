//! The settings page's categories: what it says about each key of `config.toml` and about the actions that belong
//! beside them, in page order. A key without an entry here fails `fast_settings` (AC-CONFIG-07).

use crate::vm::config::Show;
use crate::vm::config::keys::SHOW;
use crate::vm::rail::NativeOs;
use crate::vm::server_dialog::ADD_TITLE;
use crate::vm::sounds::{self, Moment};
use crate::vm::update;

/// The action that opens `config.toml`.
pub const CONFIG_OPEN: &str = "config.open";
/// The action that adds a server.
pub const SERVER_ADD: &str = "server.add";

/// When a change of a key shows, where that is not at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Now,
    NewTerminals,
    NewAgents,
}

impl From {
    /// The sentence behind the key's explanation.
    pub fn text(self) -> &'static str {
        match self {
            From::Now => "",
            From::NewTerminals => " Applies to new terminals.",
            From::NewAgents => " Applies to agents started from now on.",
        }
    }
}

/// A key's place on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub from: From,
}

/// A row that runs an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    /// The button's text.
    pub button: &'static str,
    /// The button's accessible name.
    pub name: &'static str,
}

/// `copy.settings_told`: the heading over what the user is told of ([`Item::Told`]).
pub const TOLD: &str = "Tell me when";
/// `copy.settings_told_sound`: behind the explanation of a long command, which has no sound of its own.
pub const TOLD_SOUND: &str = " Sounds like done or failed.";

/// `copy.settings_show`: what the choice `show` means, on a computer with `os`. `own`: this desktop has a place for zookeepr's
/// own notifications.
pub fn shown_by(show: Show, os: NativeOs, own: bool) -> &'static str {
    match (show, os) {
        (Show::Zookeepr, _) if own => "zookeepr shows them, with its own sounds.",
        (Show::Zookeepr, _) => {
            "Your desktop shows them, with zookeepr's sounds. It lets no program show its own in a corner."
        }
        (Show::System, NativeOs::Windows) => "Windows shows them, with its own sound.",
        (Show::System, NativeOs::Linux) => "Your desktop shows them, with its own sound.",
        (Show::Sound, _) => "Nothing is shown. You only hear zookeepr's sounds.",
        (Show::Off, _) => "Nothing is shown or played.",
    }
}

/// What a category lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Key(Entry),
    /// What the user is told of: its switch, and the sound it has of its own.
    Told(Entry, Option<Entry>),
    Action(Action),
}

const fn entry(path: &'static str, title: &'static str, about: &'static str) -> Item {
    later(From::Now, path, title, about)
}

const fn later(from: From, path: &'static str, title: &'static str, about: &'static str) -> Item {
    Item::Key(Entry {
        path,
        title,
        about,
        from,
    })
}

impl Item {
    /// The keys it is about.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        let (first, second) = match self {
            Item::Key(entry) => (Some(entry), None),
            Item::Told(entry, sound) => (Some(entry), sound.as_ref()),
            Item::Action(_) => (None, None),
        };
        first.into_iter().chain(second)
    }
}

const fn told(
    (path, title, about): (&'static str, &'static str, &'static str),
    sound: Option<(Moment, &'static str)>,
) -> Item {
    let entry = Entry {
        path,
        title,
        about,
        from: From::Now,
    };
    Item::Told(
        entry,
        match sound {
            Some((moment, title)) => Some(Entry {
                path: moment.path(),
                title,
                about: "The sound zookeepr plays then.",
                from: From::Now,
            }),
            None => None,
        },
    )
}

/// A category of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    pub items: &'static [Item],
}

/// The category of the shortcuts, which follows [`SECTIONS`].
pub const SHORTCUTS: &str = "Keyboard shortcuts";
pub const SHORTCUTS_ABOUT: &str = "Choose a shortcut, then press the new keys. Escape cancels.";

pub const SECTIONS: [Section; 8] = [
    Section {
        title: "General",
        items: &[
            entry(
                "app.start_at_login",
                "Start at login",
                "Starts zookeepr in the tray when you log in.",
            ),
            entry(
                "ui.reduce_motion",
                "Reduce motion",
                "Shows changes without sliding. The system's own setting counts too.",
            ),
            entry(
                "app.check_updates",
                "Check for updates",
                "Asks GitHub for a newer zookeepr at the start and every hour.",
            ),
            // It says what the check found.
            Item::Action(Action {
                id: update::CHECK,
                title: "Version",
                about: "",
                button: "Check now",
                name: "Check now for a newer zookeepr",
            }),
            Item::Action(Action {
                id: CONFIG_OPEN,
                title: "Config file",
                about: "Every setting is a line in config.toml, which you can also edit by hand.",
                button: "Open",
                name: "Open config file",
            }),
        ],
    },
    Section {
        title: "Notifications",
        items: &[
            entry(SHOW, "Notifications", "Who shows them, and with whose sound."),
            entry(sounds::VOLUME, "Volume", "0% is silent."),
            told(
                (
                    "notify.asks",
                    "An agent waits for you",
                    "It has a question or needs your permission.",
                ),
                Some((Moment::Asks, "When an agent waits for you")),
            ),
            told(
                ("notify.done", "An agent is done", "It finished what you asked for."),
                Some((Moment::Done, "When something is done")),
            ),
            told(
                ("notify.failed", "An agent failed", "It stopped with an error."),
                Some((Moment::Failed, "When something failed")),
            ),
            told(("notify.commands", "A long command ended", "Over 30 seconds."), None),
        ],
    },
    Section {
        title: "Terminal",
        items: &[
            entry(
                "terminal.font_size",
                "Font size",
                "Size of the terminal text, before zooming.",
            ),
            entry(
                "terminal.line_height",
                "Line height",
                "Height of a terminal line, as a multiple of the font's own.",
            ),
            later(
                From::NewTerminals,
                "terminal.scrollback_lines",
                "Scrollback lines",
                "Lines each terminal keeps above its screen.",
            ),
            later(
                From::NewTerminals,
                "terminal.scrollback_max_bytes",
                "Scrollback memory",
                "The most memory the kept lines of a terminal take.",
            ),
            entry(
                "terminal.clipboard_write",
                "Programs may copy",
                "Lets a program in a terminal put text on the clipboard. None can read it.",
            ),
            entry(
                "terminal.copy_on_select",
                "Copy when selecting",
                "Copies text as soon as you have selected it with the mouse.",
            ),
            entry(
                "terminal.closed_tabs",
                "Closed tabs kept",
                "How many closed tabs can be opened again. 0 keeps none.",
            ),
            entry(
                "terminal.closed_tab_days",
                "Closed tabs kept for",
                "For how many days a closed tab can be opened again.",
            ),
            later(
                From::NewTerminals,
                "shell.windows",
                "Shell on Windows",
                "Automatic takes PowerShell 7, else Windows PowerShell.",
            ),
            later(
                From::NewTerminals,
                "shell.unix",
                "Shell on Linux",
                "Automatic takes your login shell.",
            ),
            later(
                From::NewTerminals,
                "shell_integration.enabled",
                "Shell integration",
                "Lets a shell report its folder and its prompts.",
            ),
            Item::Action(Action {
                id: crate::vm::variables::OPEN,
                title: "Variables",
                about: "Environment variables for new terminals and agents, for all, a project or a worktree. Kept as plain text.",
                button: "Edit",
                name: "Edit variables",
            }),
        ],
    },
    Section {
        title: "Environments",
        items: &[
            entry(
                "environments.hidden",
                "Environments in the rail",
                "The WSL distros the rail shows.",
            ),
            // The servers stand below it.
            Item::Action(Action {
                id: SERVER_ADD,
                title: "Servers",
                about: "Servers you reach with SSH. Terminals and agents run there and go on without zookeepr.",
                button: "Add",
                name: ADD_TITLE,
            }),
        ],
    },
    Section {
        title: "Files and changes",
        items: &[entry(
            "files.editor",
            "Editor for files",
            "The program \"Open in\" starts, with its options; {path} and {line} can stand in them. Automatic takes VS Code, \
             Cursor, Zed or Sublime Text, if installed.",
        )],
    },
    Section {
        title: "Agents",
        items: &[
            Item::Action(Action {
                id: "skills.open",
                title: "Agents page",
                about: "Set up the skill and session hook of your agents, and update the agents.",
                button: "Open",
                name: "Open Agents page",
            }),
            entry(
                "resume.enabled",
                "Resume agents",
                "Starts agents again in their conversation after a restart.",
            ),
            entry(
                "resume.max_parallel_agents",
                "Agents resumed at once",
                "How many agents start at the same time after a restart.",
            ),
            entry(
                "resume.harness_hooks",
                "Session hooks",
                "Lets the setup of an agent add its hook, so one you start by hand resumes too. Off removes the hooks.",
            ),
            later(
                From::NewAgents,
                "agents.codex_no_daemon",
                "Codex without its daemon",
                "Runs Codex on its own. Automatic does so where Codex can.",
            ),
            entry(
                "agents.check_updates",
                "Look for new agent versions",
                "Asks the makers of your agents, at most once a day, whether a newer version exists.",
            ),
            entry(
                "agents.update_before_resume",
                "Update before resuming",
                "When agents come back after a restart and a newer version of them is known.",
            ),
        ],
    },
    Section {
        title: "Usage",
        items: &[
            entry(
                "usage.show_remaining",
                "Show what is left",
                "Shows the share of a limit that is left instead of the share used.",
            ),
            entry(
                "usage.claude.enabled",
                "Claude",
                "Shows your Claude limits in the rail.",
            ),
            entry(
                "usage.claude.poll",
                "Ask Anthropic for Claude's numbers",
                "Asks Anthropic with your saved Claude login. When off, the numbers come from Claude while it runs.",
            ),
            later(
                From::NewAgents,
                "usage.claude.statusline",
                "Read Claude's numbers while it runs",
                "Adds a status line to Claude that passes its limits on. Your own status line stays.",
            ),
            entry("usage.codex.enabled", "Codex", "Shows your Codex limits in the rail."),
            entry(
                "usage.copilot.enabled",
                "Copilot",
                "Shows your Copilot limits in the rail.",
            ),
        ],
    },
    Section {
        title: "Log",
        items: &[
            entry(
                "log.level",
                "Log detail",
                "How much the app writes to app.log. ZOOKEEPR_LOG wins over it.",
            ),
            Item::Action(Action {
                id: "errors.open",
                title: "Errors",
                about: "What went wrong lately, kept on this computer.",
                button: "Show",
                name: "Show errors",
            }),
            Item::Action(Action {
                id: "logs.open",
                title: "Logs folder",
                about: "Holds the files zookeepr writes its log to.",
                button: "Open",
                name: "Open logs folder",
            }),
        ],
    },
];
