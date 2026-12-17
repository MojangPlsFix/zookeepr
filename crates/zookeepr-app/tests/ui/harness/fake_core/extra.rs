//! An agent terminal added to the connected core for one test ([`Driver::add_agent`]).

use std::path::PathBuf;

use serde_json::json;

use super::{Client, Driver, test_bin, test_home};
use crate::harness::remove_home;

/// An agent terminal added to the connected core for one test and closed when dropped, so the shared core is
/// left as it was seeded (a result marked seen, or a stray tab, would reach the next case).
pub struct Extra {
    client: Client,
    pub id: String,
    dir: PathBuf,
}

impl Driver {
    /// Starts a terminal beside the seeded tab `like` (fixture id: same worktree) whose program reports each of
    /// `reports` (`[(state, msg)]`) in order as it starts, titled `title`.
    pub fn add_agent(&mut self, like: &str, title: &str, reports: &[(&str, &str)]) -> Extra {
        let connected = self
            .core
            .as_ref()
            .unwrap_or_else(|| panic!("{}: no FakeCore to add a terminal to", self.scenario));
        let core = connected.core.clone();
        let log = PathBuf::new();
        let mut client = Client::open(&core.selected_core().launch, log);
        let like = core.id(like).to_owned();
        let listed = client.call("terminal.list", json!({}));
        let cwd = listed
            .as_array()
            .and_then(|tabs| tabs.iter().find(|t| t["id"] == like.as_str()))
            .map(|t| t["cwd"].clone())
            .unwrap_or_else(|| panic!("FakeCore: no terminal {like} listed: {listed}"));
        let dir = test_home(false);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
        let mut bytes = Vec::new();
        for (state, msg) in reports {
            let mut pairs = vec![
                ("state".to_owned(), (*state).to_owned()),
                ("app".to_owned(), "codex".to_owned()),
            ];
            if !msg.is_empty() {
                pairs.push(("msg".to_owned(), (*msg).to_owned()));
            }
            bytes.extend(zookeepr_testkit::script::status_report(&pairs));
        }
        let screen = dir.join("extra.vt");
        std::fs::write(&screen, bytes).unwrap_or_else(|e| panic!("write {}: {e}", screen.display()));
        let made = client.call(
            "terminal.new",
            json!({ "cwd": cwd, "argv": [test_bin("zk-emit"), "--screen", screen], "title": title }),
        );
        let id = made["id"]
            .as_str()
            .unwrap_or_else(|| panic!("terminal.new: {made}"))
            .to_owned();
        client.await_status(&id);
        Extra { client, id, dir }
    }
}

impl Extra {
    /// What the core knows of the attached app's `app.view`: the visible terminal and whether the window is focused.
    pub fn app_view(&mut self) -> (Option<String>, bool) {
        let status = self.client.call("status", json!({}));
        let app = &status["app"];
        (
            app["visible_terminal"].as_str().map(str::to_owned),
            app["focused"].as_bool().unwrap_or(false),
        )
    }
}

impl Drop for Extra {
    fn drop(&mut self) {
        // A case that failed already is unwinding: a refused close must not abort the process on top of it.
        let (client, id) = (&mut self.client, &self.id);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            client.call("terminal.close", json!({ "id": id }));
        }));
        remove_home(&self.dir);
    }
}
