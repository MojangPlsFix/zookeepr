//! `core.linger` and what a login over SSH means to a core that is a unit (docs/DECISIONS.md "Linux servers over SSH"): the
//! IO of [`crate::core::linger`].

use std::sync::{Mutex, PoisonError};

use zookeepr_proto::linger::LingerResult;

use super::launch::caller_env;
use super::launch::copy::unique_suffix;
use super::platform;
use super::server::Shared;
use crate::core::linger::{Linger, answer};

/// Turns linger on and moves the instance out of the login's session, one request at a time. What was done stays done, so
/// a request after a failed one goes on with the rest. Where no logout ends anything there is nothing to do.
pub(super) fn keep(shared: &Shared) -> LingerResult {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let caller = caller_env();
    let user = caller.get("USER").unwrap_or_default();
    if !shared.hub.live().logout_ends {
        return answer(Linger::On, false, user);
    }
    let linger = platform::sys_enable_linger(&caller);
    let socket = shared
        .info
        .paths
        .get("socket")
        .and_then(|path| path.as_str())
        .unwrap_or_default();
    let left = linger != Linger::On
        || platform::sys_leave_session(socket, &format!("zookeepr-kept-{}", unique_suffix()))
            .inspect_err(|err| tracing::warn!(%err, "linger is on, but a logout still ends what runs now"))
            .is_err();
    if !left {
        tracing::info!("linger is on: the core and its terminals outlive the logout");
        shared.hub.set_ends(|ends| *ends = super::hub::Ends::default());
        shared.hub.publish_core(&shared.info);
    }
    answer(linger, left, user)
}

/// A `keepalive` came. On a Linux server it says that an app came over SSH to a core somebody there had started
/// (`launch::keep_login`); where logind ends that `keepalive` with its login, the core ends too.
pub(super) fn login_came(shared: &Shared) {
    let ends =
        shared.info.env.kind != zookeepr_proto::handshake::EnvKind::Wsl && platform::sys_unit_ends(&caller_env());
    if shared.hub.set_ends(|now| now.unit = ends) {
        shared.hub.publish_core(&shared.info);
    }
}
