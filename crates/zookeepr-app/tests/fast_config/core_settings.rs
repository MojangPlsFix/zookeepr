//! What of the config reaches the core (`core.settings`).

use zookeepr_app::vm::config::{Config, CoreOs};
use zookeepr_proto::closed::ClosedLimits;
use zookeepr_proto::msg::{
    AgentSettings, AutoBool, ClaudeUsage, ProviderUsage, ResumeSettings, Scrollback, Settings, UpdateBeforeResume,
    UsageSwitches,
};

use super::parse;

/// The daemon-relevant keys reach `core.settings`: defaults equal the wire defaults (but this app can ask before the
/// restore, which one that leaves `update_before_resume` out cannot), each key maps to its field,
/// and `[shell]` follows the core's OS.
#[test]
fn core_settings_follow_config() {
    for os in [CoreOs::Windows, CoreOs::Unix] {
        let mut wire = Settings::default();
        assert_eq!(wire.agents.update_before_resume, None);
        wire.agents.update_before_resume = Some(UpdateBeforeResume::Ask);
        assert_eq!(Config::default().core_settings(os), wire);
    }
    let (config, warnings) = parse(
        r#"
        [terminal]
        closed_tabs = 3
        closed_tab_days = 2
        scrollback_lines = 100
        scrollback_max_bytes = 4096
        [shell]
        windows = 'C:\pwsh.exe'
        unix = "/bin/fish"
        [shell_integration]
        enabled = false
        [resume]
        enabled = false
        max_parallel_agents = 5
        harness_hooks = false
        [agents]
        codex_no_daemon = true
        check_updates = false
        update_before_resume = "always"
        [usage.claude]
        enabled = false
        poll = false
        statusline = false
        [usage.codex]
        enabled = false
        [usage.copilot]
        enabled = false
        "#,
    )
    .expect("parse");
    assert_eq!(warnings, vec![]);
    let unix = config.core_settings(CoreOs::Unix);
    assert_eq!(
        unix,
        Settings {
            variables: Default::default(),
            shell: "/bin/fish".to_owned(),
            shell_integration: false,
            scrollback: Scrollback {
                lines: 100,
                max_bytes: 4096
            },
            resume: ResumeSettings {
                enabled: false,
                max_parallel_agents: 5,
                harness_hooks: false
            },
            agents: AgentSettings {
                codex_no_daemon: AutoBool::Fixed(true),
                check_updates: false,
                update_before_resume: Some(UpdateBeforeResume::Always)
            },
            usage: UsageSwitches {
                claude: ClaudeUsage {
                    enabled: false,
                    poll: false,
                    statusline: false
                },
                codex: ProviderUsage { enabled: false },
                copilot: ProviderUsage { enabled: false },
            },
            closed: ClosedLimits { tabs: 3, days: 2 },
        }
    );
    let windows = config.core_settings(CoreOs::Windows);
    assert_eq!(windows.shell, r"C:\pwsh.exe");
    assert_eq!(
        Settings {
            shell: unix.shell.clone(),
            ..windows
        },
        unix,
        "only the shell depends on the OS"
    );

    let (off, _) = parse("[agents]\ncodex_no_daemon = false\n").expect("parse");
    assert_eq!(
        off.core_settings(CoreOs::Unix).agents.codex_no_daemon,
        AutoBool::Fixed(false)
    );
    for (word, want) in [
        ("ask", UpdateBeforeResume::Ask),
        ("always", UpdateBeforeResume::Always),
        ("never", UpdateBeforeResume::Never),
    ] {
        let (config, _) = parse(&format!("[agents]\nupdate_before_resume = \"{word}\"\n")).expect("parse");
        let agents = config.core_settings(CoreOs::Unix).agents;
        assert_eq!(agents.update_before_resume, Some(want));
    }
    // Only `[usage.claude]` switched: the other providers stay on.
    let (claude, _) = parse("[usage.claude]\npoll = false\n").expect("parse");
    let usage = claude.core_settings(CoreOs::Unix).usage;
    assert_eq!(
        (usage.claude.enabled, usage.claude.poll, usage.claude.statusline),
        (true, false, true)
    );
    assert!(usage.codex.enabled && usage.copilot.enabled);
}
