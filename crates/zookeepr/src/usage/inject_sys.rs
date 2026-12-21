//! IO shell of the statusline injection (M4.Q11): reads the user, project and local settings files (never writes
//! them) and names the instance's [`crate::serving`] executable, since a harness outlives the core that started
//! it; the decision is [`super::inject`].

use std::io::Read;
use std::path::Path;

use zookeepr_proto::msg::ClaudeUsage;

use super::inject::{self, Inputs};

/// A settings file is never read past this; a larger one is not a settings file.
const MAX_FILE: u64 = 1 << 20;

/// The text of the settings file `path`: only a regular file is read. A FIFO would block `open` until a writer
/// came, and this runs under the launch lock; the check is by metadata, the open is non-blocking where the
/// platform has it, and the opened handle is checked again.
fn read(path: &Path) -> Option<String> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_FILE).read_to_string(&mut text).ok()?;
    Some(text)
}

/// The `--settings` value of a Claude launch in `cwd` under this process's instance layout, `None` when none is
/// to be added (switches off, a statusline the user or repo owns, no way to locate the executable).
pub fn settings(switches: &ClaudeUsage, cwd: Option<&str>) -> Option<String> {
    if !(switches.enabled && switches.statusline) {
        return None;
    }
    let layout = crate::layout::resolve_current().ok()?;
    let exe = crate::serving::exe(&layout.state);
    let project = cwd.map(|cwd| Path::new(cwd).join(".claude"));
    let user = read(&layout.providers.claude.join("settings.json"));
    let project_text = project.as_ref().and_then(|dir| read(&dir.join("settings.json")));
    let local = project.as_ref().and_then(|dir| read(&dir.join("settings.local.json")));
    inject::settings(&Inputs {
        enabled: true,
        exe: exe.to_str()?,
        windows: cfg!(windows),
        user: user.as_deref(),
        project: project_text.as_deref(),
        local: local.as_deref(),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use rustix::fs::{CWD, FileType, Mode};

    use super::*;

    #[test]
    fn a_fifo_settings_file_is_not_read_and_does_not_block() {
        let dir = std::env::temp_dir().join(format!("zk-inject-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("settings.json");
        rustix::fs::mknodat(CWD, &fifo, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
        let regular = dir.join("regular.json");
        std::fs::write(&regular, "{}").unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send((read(&fifo), read(&regular)));
        });
        let got = rx.recv_timeout(Duration::from_secs(5)).expect("read blocked on a FIFO");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, (None, Some("{}".to_owned())));
    }
}
