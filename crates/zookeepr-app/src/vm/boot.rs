//! The D42 boot rule (M3.A13; PLAN §Tray and login lifecycle): which environments the app connects when it starts,
//! the login launch (tray-only, `--background`) and a normal start alike. Connecting a stopped distro boots it, so
//! at start the app connects the running environments (that boots nothing), the distros whose cached snapshot
//! (`envs/wsl-<hash8>.json`) had live agent terminals, so their agents resume after a reboot without the window
//! opening, and the selected environment. Afterwards a stopped distro connects only after a confirmed start
//! ([`env_chooser::connects`], D37). The daemons never register themselves for autostart; the app's login entry
//! (`vm/autostart.rs`) is the only one.

use crate::vm::env_chooser;
use crate::vm::rail::EnvState;

/// Whether the app connects an environment when it starts: one discovery reported running (native always is), or
/// a stopped distro whose snapshot `had_live_agents`, or the `selected` one (`ui.json` `selected_env`, as the start
/// resolved it).
pub fn connects_at_start(discovered: EnvState, had_live_agents: bool, selected: bool) -> bool {
    env_chooser::connects(discovered, had_live_agents || selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopped_distros_boot_only_for_live_agents_or_selection() {
        for (had_live_agents, selected) in [(false, false), (true, false), (false, true), (true, true)] {
            assert!(connects_at_start(EnvState::Connected, had_live_agents, selected));
            assert_eq!(
                connects_at_start(EnvState::Stopped, had_live_agents, selected),
                had_live_agents || selected,
                "stopped, live agents {had_live_agents}, selected {selected}"
            );
        }
    }
}
