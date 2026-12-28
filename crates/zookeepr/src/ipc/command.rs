//! Tells the app when the login shell does not find the `zookeepr` it put here ([`crate::env::command`]).

use std::path::Path;
use std::sync::Arc;

use super::server::Shared;
use crate::env::command;

/// Looks once the login shell has answered, on a thread of its own: that can take seconds.
pub(super) fn look(shared: &Arc<Shared>) {
    let shared = Arc::clone(shared);
    let looks = std::thread::Builder::new()
        .name("zk-command".to_owned())
        .spawn(move || {
            let home = Path::new(&shared.info.env.home);
            if shared
                .agents
                .users_path()
                .is_some_and(|path| command::hidden(home, path))
            {
                tracing::info!("the login shell does not look for programs in ~/.local/bin");
                shared.hub.set_command_hidden();
                shared.hub.publish_core(&shared.info);
            }
        });
    if let Err(err) = looks {
        tracing::warn!(%err, "cannot check whether the login shell finds zookeepr");
    }
}
