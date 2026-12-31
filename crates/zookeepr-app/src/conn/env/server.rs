//! What is different about an environment that is a server over SSH: which states it has, what they say, and the one change
//! the user can have made there (`core.linger`). The decisions are `vm/server_state.rs`.

use serde_json::{Value, json};
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::linger::{CORE_LINGER, LingerResult};
use zookeepr_proto::model::EnvId;

use super::refusal::refused;
use super::{EnvConn, Pending, Update};
use crate::conn::Before;
use crate::vm::conn_state::{Banner, Phase, window_title};
use crate::vm::env_chooser::{self, Notice};
use crate::vm::network_login;
use crate::vm::rail::EnvState;
use crate::vm::server::{Destination, Server};
use crate::vm::server_state::{self, Linger, Link, ServerBanner};
use crate::vm::upgrade::Upgrade;
use crate::vm::wsl_id;

impl EnvConn {
    /// The server this environment is.
    fn server(&self) -> Option<Server> {
        let Ok(EnvId::Ssh(key)) = self.spec.id.parse() else {
            return None;
        };
        let deploy = self.spec.launch.as_ref().and_then(|launch| launch.deploy.as_ref());
        let destination = match deploy {
            Some(Before::Server(ssh)) => ssh.destination.clone(),
            Some(Before::Distro(_)) | None => Destination::new(key.as_str()).ok()?,
        };
        Some(Server {
            key,
            destination,
            name: Some(self.spec.name.clone()),
        })
    }

    /// The user signed in as an administrator there, which only a Windows server says.
    pub fn as_administrator(&self) -> bool {
        self.link.as_ref().is_some_and(super::Link::administrator)
    }

    fn server_link<'a>(&'a self, server: &'a Server) -> Link<'a> {
        Link {
            server,
            phase: self.state.phase(),
            reason: self.state.reason(),
            asked: self.state.asked(),
            asking: self.state.asked() && self.link.is_some() && !self.answered,
            installing: self.installing,
        }
    }

    /// A distro that is not connected: it was found not running, and starts when the user says so.
    fn distro_stopped(&self) -> bool {
        !self.linked && self.state.phase() != Phase::Connected && wsl_id::distro_of(&self.spec.id).is_some()
    }

    /// The rail's state.
    pub fn rail_state(&self) -> EnvState {
        if self.state.is_stopped() {
            return EnvState::Stopped;
        }
        match self.server() {
            Some(server) => server_state::rail_state(&self.server_link(&server), self.linked),
            None => env_chooser::env_state(self.state.phase(), self.linked),
        }
    }

    /// Why the server is not connected, as its row on the settings page tells it: at once, with no wait for a short loss.
    pub fn why_away(&self) -> Option<ServerBanner> {
        let server = self.server()?;
        if self.state.is_removed() && self.state.is_stopped() {
            Some(server_state::gone_banner(&server))
        } else if self.state.is_stopped() {
            Some(server_state::stopped_banner(&server))
        } else {
            server_state::banner(&self.server_link(&server))
        }
    }

    /// The banner above the terminal at `now`.
    pub fn banner(&self, now: u64) -> Option<Banner> {
        if self.distro_stopped() {
            let name = self.spec.name.clone();
            return Some(Banner::DistroStopped { name });
        }
        let mut banner = self.state.banner(now, &self.spec.name);
        if let Some(Banner::DistroStarting { setting_up, .. }) = &mut banner {
            *setting_up = self.installing.is_some();
        }
        // The core's refusal of the silent restart counted those of that moment.
        if let Some(Banner::Update { live_terminals, .. }) = &mut banner
            && self.terminals_live()
        {
            *live_terminals = u32::try_from(self.running()).unwrap_or(u32::MAX);
        }
        let Some(server) = self.server() else {
            return banner.or_else(|| self.network_banner(None));
        };
        if banner.is_none() {
            return self.network_banner(Some(&server));
        }
        match banner {
            Some(Banner::Degraded { .. }) => {
                let core = self.welcome.as_ref();
                let offered = core.is_some_and(|core| core.features.iter().any(|f| f == CORE_LINGER));
                Some(Banner::Server(server_state::logout_banner(
                    &server,
                    offered,
                    &self.linger,
                )))
            }
            Some(Banner::Disconnected | Banner::NotRunning) => {
                server_state::banner(&self.server_link(&server)).map(Banner::Server)
            }
            Some(Banner::Stopped) if self.state.is_removed() => {
                Some(Banner::Server(server_state::gone_banner(&server)))
            }
            Some(Banner::Stopped) => Some(Banner::Server(server_state::stopped_banner(&server))),
            Some(
                Banner::Update { .. }
                | Banner::Restarting
                | Banner::SafeMode
                | Banner::Taken { .. }
                | Banner::DistroStopped { .. }
                | Banner::DistroStarting { .. }
                | Banner::Server(_),
            )
            | None => banner,
        }
    }

    /// What the core's programs lack because a login over the network started it, until the user read it.
    fn network_banner(&self, server: Option<&Server>) -> Option<Banner> {
        let core = self.welcome.as_ref()?;
        let shown = self.state.phase() == Phase::Connected && !self.network_read && !self.moving;
        if !shown || !core.warnings.iter().any(|w| w == network_login::CODE) {
            return None;
        }
        let newer = Upgrade::is_newer(&core.build, self.link_build.as_deref());
        Some(Banner::Server(network_login::banner(server, newer)))
    }

    /// The user read [`EnvConn::network_banner`].
    pub fn read_network(&mut self) {
        self.network_read = true;
    }

    /// The window's title while the environment is selected ([`ConnState::title`]); nothing reconnects a stopped distro.
    pub fn title(&self, blocked: u32) -> String {
        if self.distro_stopped() {
            window_title(blocked)
        } else {
            self.state.title(blocked)
        }
    }

    /// The muted second line of the rail's tooltip at `now`.
    pub fn note(&self, now: u64) -> Option<String> {
        let Some(server) = self.server() else {
            return self.state.note(now, &self.spec.name);
        };
        if self.state.is_stopped() {
            return None;
        }
        if self.state.phase() == Phase::Connected {
            return self.state.degraded().then(|| server_state::ends(&server));
        }
        server_state::note(&self.server_link(&server))
    }

    /// The panel's line while the environment is in rail state `state` and cannot be used.
    pub fn panel_notice(&self, state: EnvState, now: u64) -> Option<Notice> {
        if wsl_id::distro_of(&self.spec.id).is_some() && self.linked && self.state.is_stopped() {
            // The distro may run: only its core was stopped, which the banner says.
            return server_state::panel_notice(&self.spec.name, state, None, true);
        }
        if !self.on_server() {
            let mut notice = env_chooser::notice(&self.spec.id, &self.spec.name, state);
            if let Some(notice) = notice.as_mut().filter(|_| self.installing.is_some()) {
                notice.text = env_chooser::starting_text(&self.spec.name, true);
            }
            return notice;
        }
        let told = matches!(self.banner(now), Some(Banner::Server(_)));
        server_state::panel_notice(&self.spec.name, state, self.installing, told)
    }

    /// `core.linger`: the server keeps the user's programs after he disconnects. Only for his click; one at a time.
    pub fn keep_running(&mut self) -> bool {
        if !self.on_server() || self.linger == Linger::Asked || !self.request(CORE_LINGER, json!({}), Pending::Linger) {
            return false;
        }
        self.linger = Linger::Asked;
        true
    }

    /// The answer to [`EnvConn::keep_running`]. That it worked came as a `core` event before, which ends the banner.
    pub(super) fn lingers(&mut self, reply: Result<Value, &ErrorBody>) -> Vec<Update> {
        let mut updates = vec![Update::Phase];
        self.linger = match reply.map(serde_json::from_value::<LingerResult>) {
            Ok(Ok(LingerResult { state })) => Linger::Told(state),
            Ok(Err(error)) => {
                tracing::error!(%error, "an answer about linger that cannot be read");
                Linger::Untold
            }
            Err(error) => {
                updates.extend(refused(CORE_LINGER, error));
                Linger::Untold
            }
        };
        updates
    }
}
