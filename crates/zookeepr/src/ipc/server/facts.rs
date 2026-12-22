//! What the daemon's terminals need from it ([`Facts`]) and, for `core serve`, making the `zookeepr` they run this
//! build ([`crate::serving`]).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zookeepr_proto::model::EnvId;

use crate::core::info::DaemonInfo;
use crate::env::Probe;
use crate::ipc::hub::Hub;
use crate::term::{Facts, Relaunch};

/// Before anything is served: the terminals' `zookeepr`, old ones too, is this executable's build from here on.
pub(super) fn install_serving() -> io::Result<()> {
    let layout = crate::layout::resolve_current().map_err(io::Error::other)?;
    crate::serving::install(&layout.state, &std::env::current_exe()?)
}

/// The facts the terminals of a daemon described by `info` and serving `socket` need; `core` is `core serve`'s
/// shell-integration dir and start-time probe. Only `core serve` brings hand-typed agents back inside their shells
/// (D41), with launch files in its instance's state dir, and keeps pasted files, in `<state>/files`.
pub(super) fn term_facts(info: &DaemonInfo, socket: &Path, core: Option<(PathBuf, Arc<Probe>)>, hub: &Hub) -> Facts {
    let exe = std::env::current_exe().ok();
    let layout = core.as_ref().and_then(|_| crate::layout::resolve_current().ok());
    let files = layout.as_ref().map(|layout| layout.state.join("files"));
    // `core serve`'s terminals outlive it: they run the `zookeepr` of whichever core serves ([`crate::serving`]).
    let bin_dir = match &layout {
        Some(layout) => crate::serving::dir(&layout.state),
        None => exe
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_default(),
    };
    let resume = layout
        .zip(exe)
        .map(|(layout, helper)| Relaunch::at(&layout.state, helper));
    let (shell_dir, probe) = core.unzip();
    Facts {
        env: info.env.id.parse().unwrap_or(EnvId::Native),
        home: PathBuf::from(&info.env.home),
        socket: socket.to_path_buf(),
        bin_dir,
        shell_dir,
        probe,
        persistence: info.durability(hub.keeper_flag()),
        resume,
        files,
    }
}
