//! The `[[setup]]` rows of a scenario (FIXTURES §7.12): the harnesses its environments have, and the state of each
//! one's setup when the app connects.

use std::path::Path;

use serde_json::json;
use zookeepr_proto::setup::SetupState;

use super::{FakeCore, client::Client};
use crate::harness::scenario::Fixture;

pub struct Row {
    pub env: String,
    pub harness: String,
    pub state: SetupState,
}

/// The rows of scenario `id`; none in most.
pub fn rows(id: &str) -> Vec<Row> {
    let table = Fixture::raw(id);
    let rows = table.get("setup").and_then(toml::Value::as_array);
    rows.into_iter()
        .flatten()
        .map(|row| {
            let text = |key: &str| {
                let value = row.get(key).and_then(toml::Value::as_str);
                value
                    .unwrap_or_else(|| panic!("{id}: [[setup]] has no {key}"))
                    .to_owned()
            };
            let state = json!(text("status"));
            Row {
                env: text("env"),
                harness: text("harness"),
                state: serde_json::from_value(state).unwrap_or_else(|e| panic!("{id}: [[setup]] status: {e}")),
            }
        })
        .collect()
}

impl FakeCore {
    /// Brings the setup of every harness of `rows` into its state, whatever the scenario's last run left: what is
    /// installed is, an edited skill is edited, and an update is due where the skill is missing.
    pub(super) fn reset_setup(&self, rows: &[Row]) {
        for env in &self.envs {
            let Some(core) = &env.core else { continue };
            let own: Vec<&Row> = rows.iter().filter(|row| row.env == env.id).collect();
            if own.is_empty() {
                continue;
            }
            for dir in ["skills", "providers"] {
                remove(&core.home.join(dir));
            }
            let mut client = Client::open(&core.launch, core.home.join("state/core.log"));
            client.call("setup.answer", json!({"answer": "choose"}));
            let set_up = own.iter().filter(|row| row.state != SetupState::NotInstalled);
            let names: Vec<&str> = set_up.map(|row| row.harness.as_str()).collect();
            client.call("setup.install", json!({ "harnesses": names }));
            for row in own {
                let root = if row.harness == "claude" { "claude" } else { "agents" };
                let skill = core.home.join("skills").join(root).join("zookeepr");
                match row.state {
                    SetupState::UpdateAvailable => remove(&skill),
                    SetupState::Modified => std::fs::write(skill.join("SKILL.md"), "Mine now.\n")
                        .unwrap_or_else(|e| panic!("edit the skill of {}: {e}", row.harness)),
                    SetupState::Installed | SetupState::NotInstalled => {}
                    other => panic!("[[setup]] cannot seed {other:?}"),
                }
            }
        }
    }
}

fn remove(dir: &Path) {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => panic!("remove {}: {e}", dir.display()),
        _ => {}
    }
}
