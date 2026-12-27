//! The git of an instance's daemon: the shim that logs every run, or none until the test installs it.

use std::fs;

use serde_json::Value;

use super::{Instance, InstanceBuilder, TestHome};
use crate::{Must, bin_dir};

impl InstanceBuilder {
    /// The daemon's `git` is `git-shim` (logging to `<h>/git-shim.log`, then running the real git of the test's
    /// `PATH`), first on its `PATH` in `<h>/gitbin`. Its repository discovery stops at the instance roots, so a
    /// directory of the instance is outside every repository unless the test makes one.
    pub fn git_shim(mut self) -> Self {
        self.git_shim = true;
        self
    }

    /// The daemon's `PATH` has no git: `<h>/gitbin`, in which [`Instance::install_git`] puts one, is first on it, and on Linux
    /// the system's directories are not. Repositories are looked for no further up than with [`InstanceBuilder::git_shim`].
    pub fn without_git(mut self) -> Self {
        self.without_git = true;
        self
    }
}

impl Instance {
    /// The user installs git: `git-shim`, which runs the test's own, is `git` for the daemon of an instance built
    /// [`InstanceBuilder::without_git`].
    #[track_caller]
    pub fn install_git(&self) {
        let exe = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let shim = bin_dir().join(exe("git-shim"));
        fs::copy(shim, self.home.path("gitbin").join(exe("git"))).must("install git");
    }
}

impl TestHome {
    /// The `git-shim.log` lines, one JSON object per git invocation of a [`InstanceBuilder::git_shim`] daemon. A
    /// last line still being written (a background refresh's git) is not a line yet.
    pub fn git_shim_log(&self) -> Vec<Value> {
        fs::read_to_string(self.path("git-shim.log"))
            .unwrap_or_default()
            .split_inclusive('\n')
            .filter_map(|line| line.strip_suffix('\n'))
            .map(|line| serde_json::from_str(line.trim_end_matches('\r')).must(format!("git-shim.log line {line:?}")))
            .collect()
    }
}
