//! IO shell of the statusline injection (M4.Q11): reads the user, project and local settings files (never writes
//! them) and names the instance's [`crate::serving`] executable, since a harness outlives the core that started
//! it; the decision is [`super::inject`].

use std::io::Read;
use std::path::Path;

use zookeepr_proto::msg::ClaudeUsage;

use super::inject::{self, Inputs};
use crate::files::here::Here;

/// A settings file is never read past this; a larger one is not a settings file.
const MAX_FILE: u64 = 1 << 20;

/// The text of the settings file `path`: only a regular file is read. A FIFO would block `open` until a writer
/// came, and this runs under the launch lock; the check is by metadata, the open is non-blocking where the
/// platform has it, and the opened handle is checked again.
fn read(path: &Here) -> Option<String> {
    let (file, _) = path.open().ok()??;
    let mut text = String::new();
    file.take(MAX_FILE).read_to_string(&mut text).ok()?;
    Some(text)
}

/// The `--settings` value of a Claude launch in `cwd` with the config folder `config` under this process's instance layout, `None` when none is
/// to be added (switches off, a statusline the user or repo owns, no way to locate the executable).
pub fn settings(switches: &ClaudeUsage, config: &Path, cwd: Option<&str>) -> Option<String> {
    if !(switches.enabled && switches.statusline) {
        return None;
    }
    let layout = crate::layout::resolve_current().ok()?;
    let exe = crate::serving::exe(&layout.state);
    let user = read(&Here::users(config.join("settings.json")));
    // The folder is a repository's, and so are the links in it.
    let project = |file: &str| read(&Here::inside(cwd?, file).ok()?);
    let project_text = project(".claude/settings.json");
    let local = project(".claude/settings.local.json");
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
            let _ = tx.send((read(&Here::users(fifo)), read(&Here::users(regular))));
        });
        let got = rx.recv_timeout(Duration::from_secs(5)).expect("read blocked on a FIFO");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, (None, Some("{}".to_owned())));
    }
}
