//! The app's state dir on disk.

use std::{fs, io, path::Path};

use zookeepr_proto::layout;

use super::layout_inputs;

/// Makes the state dir, the user's alone as the core makes it (`zookeepr::layout::prepare_state_dir`): the app may be the
/// first of the two here.
pub fn prepare_state_dir(state: &Path) -> io::Result<()> {
    let (platform, env, cwd) = layout_inputs().map_err(io::Error::other)?;
    sys_state_dir(state, layout::owns_state(platform, &env, &cwd, state))
}

#[cfg(unix)]
fn sys_state_dir(dir: &Path, own: bool) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let found = fs::symlink_metadata(dir)?;
    if own && found.is_dir() && found.permissions().mode() & 0o777 != 0o700 {
        // The core says so in its log where that cannot be.
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

#[cfg(not(unix))]
fn sys_state_dir(dir: &Path, _own: bool) -> io::Result<()> {
    fs::create_dir_all(dir)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// AC-SEC-19.
    #[test]
    fn the_app_closes_its_state_dir_to_others() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = std::env::temp_dir().join(format!("zk-app-state-{}", std::process::id()));
        let state = root.join("zookeepr");
        let mode = || fs::metadata(&state).unwrap().permissions().mode() & 0o777;
        sys_state_dir(&state, true).unwrap();
        assert_eq!(mode(), 0o700);
        for (own, left) in [(false, 0o755), (true, 0o700)] {
            fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
            sys_state_dir(&state, own).unwrap();
            assert_eq!(mode(), left);
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
