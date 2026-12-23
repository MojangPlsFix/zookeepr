//! What the settings page says about each key of `config.toml`, in page order. A key without an entry here fails
//! `fast_settings` (AC-CONFIG-07).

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

const fn entry(path: &'static str, title: &'static str, about: &'static str) -> Entry {
    Entry {
        path,
        title,
        about,
        from: From::Now,
    }
}

const fn later(from: From, path: &'static str, title: &'static str, about: &'static str) -> Entry {
    Entry {
        path,
        title,
        about,
        from,
    }
}

/// A section of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    pub entries: &'static [Entry],
}

/// The section of the shortcuts, which follows [`SECTIONS`].
pub const SHORTCUTS: &str = "Keyboard shortcuts";
pub const SHORTCUTS_ABOUT: &str = "Choose a shortcut, then press the new keys. Escape cancels.";

pub const SECTIONS: [Section; 6] = [
    Section {
        title: "General",
        entries: &[
            entry(
                "app.start_at_login",
                "Start at login",
                "Starts zookeepr in the tray when you log in.",
            ),
            entry(
                "notify.os_toasts",
                "System notifications",
                "Shows a system notification when an agent needs you.",
            ),
            entry(
                "ui.reduce_motion",
                "Reduce motion",
                "Shows changes without sliding. The system's own setting counts too.",
            ),
            entry(
                "app.check_updates",
                "Check for updates",
                "Asks GitHub for a newer zookeepr at the start and once a day.",
            ),
        ],
    },
    Section {
        title: "Terminal",
        entries: &[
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
        ],
    },
    Section {
        title: "Environments",
        entries: &[entry(
            "environments.hidden",
            "Environments in the rail",
            "The WSL distros the rail shows.",
        )],
    },
    Section {
        title: "Agents",
        entries: &[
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
        ],
    },
    Section {
        title: "Usage",
        entries: &[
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
        entries: &[entry(
            "log.level",
            "Log detail",
            "How much the app writes to app.log. ZOOKEEPR_LOG wins over it.",
        )],
    },
];
