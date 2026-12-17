//! IO shell of the statusline injection (M4.Q11): reads the user, project and local settings files (never writes
//! them) and the versioned executable's path; the decision is [`super::inject`].

use std::io::Read;
use std::path::Path;

use zookeepr_proto::msg::ClaudeUsage;

use super::inject::{self, Inputs};

/// A settings file is never read past this; a larger one is not a settings file.
const MAX_FILE: u64 = 1 << 20;

fn read(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// The `--settings` value of a Claude launch in `cwd` under this process's instance layout, `None` when none is
/// to be added (switches off, a statusline the user or repo owns, no way to locate the executable).
pub fn settings(switches: &ClaudeUsage, cwd: Option<&str>) -> Option<String> {
    if !(switches.enabled && switches.statusline) {
        return None;
    }
    let root = crate::layout::resolve_current().ok()?.providers.claude;
    let exe = std::env::current_exe().ok()?;
    let project = cwd.map(|cwd| Path::new(cwd).join(".claude"));
    let user = read(&root.join("settings.json"));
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
