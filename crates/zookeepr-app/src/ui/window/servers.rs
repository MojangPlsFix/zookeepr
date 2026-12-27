//! The Linux servers of [`AppConfig`]: their connections, the names offered for a new one, and changes to `[servers]`.

use std::sync::Arc;

use gpui::App;

use super::AppConfig;
use crate::conn::Launch;
use crate::conn::env::EnvSpec;
use crate::vm::config::ChangeError;
use crate::vm::config::servers::{Listed, Step};
use crate::vm::server::Server;

/// How a server is connected; true: `ssh` may ask.
pub type ServerLaunch = Box<dyn Fn(&Server, bool) -> Launch>;

/// The host names a new server may have. Read off the UI thread.
pub type SshHosts = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

impl AppConfig {
    /// The servers to connect to when the app starts.
    pub(super) fn server_environments(&self) -> impl Iterator<Item = EnvSpec> {
        let config = self.config();
        let servers = config.servers().into_iter().map(|server| EnvSpec {
            id: server.env_id().to_string(),
            name: server.name().to_owned(),
            launch: Some(self.server_launch(&server, false)),
        });
        servers.filter(|spec| !config.environments.is_hidden(&spec.id))
    }

    /// The launch of `server`'s connection; `asking`: `ssh` may ask, which only a click of the user allows.
    pub fn server_launch(&self, server: &Server, asking: bool) -> Launch {
        (self.server_launch)(server, asking)
    }

    /// Replaces how a server is connected.
    #[cfg(feature = "ui-test")]
    pub fn set_server_launch(&mut self, launch: ServerLaunch) {
        self.server_launch = launch;
    }

    pub fn ssh_hosts(&self) -> SshHosts {
        self.ssh_hosts.clone()
    }

    /// Replaces the names a new server is offered (tests never read the user's own).
    #[cfg(feature = "ui-test")]
    pub fn set_ssh_hosts(&mut self, hosts: SshHosts) {
        self.ssh_hosts = hosts;
    }

    /// [`AppConfig::change`] for the entries of `[servers]` ([`ConfigLoader::change_servers`]).
    pub fn change_servers(
        cx: &mut App,
        edit: impl Fn(&Listed) -> Result<Vec<Step>, String>,
    ) -> (bool, Result<(), ChangeError>) {
        Self::changed(cx, |loader| loader.change_servers(edit))
    }
}
