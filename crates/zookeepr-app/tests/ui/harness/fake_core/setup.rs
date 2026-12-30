//! The `[[setup]]` rows of a scenario (FIXTURES §7.12): the harnesses its environments have, the state of each one's
//! setup when the app connects, and with `latest` its versions: what it says it is, and what its publisher answers.

use std::path::Path;

use serde_json::json;
use zookeepr_proto::setup::SetupState;

use super::{FakeCore, client::Client};
use crate::harness::scenario::Fixture;

pub struct Row {
    pub env: String,
    pub harness: String,
    pub state: SetupState,
    /// What `--version` says; the fake's own without it.
    pub version: Option<String>,
    /// The published version. Its updater installs it, or never ends with `updater = "waits"`.
    pub latest: Option<String>,
    updater_waits: bool,
}

/// Where the harness of a row is published (`crates/zookeepr/src/agent/harness/`), and the answer's form.
fn published(row: &Row, latest: &str) -> (&'static str, serde_json::Value) {
    match row.harness.as_str() {
        "claude" => ("https://downloads.claude.ai/claude-code-releases/latest", json!(latest)),
        "codex" => (
            "https://releases.openai.com/codex/channels/latest",
            json!({ "tag_name": latest }),
        ),
        "copilot" => (
            "https://api.github.com/repos/github/copilot-cli/releases/latest",
            json!({ "tag_name": format!("v{latest}") }),
        ),
        other => panic!("[[setup]] cannot publish {other}"),
    }
}

/// The publishers' answers to the core of `home`, before it starts; without any it asks nobody.
pub(super) fn publish(home: &Path, rows: &[&Row]) {
    let answers: serde_json::Map<_, _> = rows
        .iter()
        .filter_map(|row| Some(published(row, row.latest.as_deref()?)))
        .map(|(url, body)| (url.to_owned(), json!([{ "body": body }])))
        .collect();
    if !answers.is_empty() {
        let script = home.join("test/http.json");
        std::fs::write(&script, json!({ "published": answers }).to_string())
            .unwrap_or_else(|e| panic!("write {}: {e}", script.display()));
    }
}

/// The versions of the fakes in `fakes` as the scenario has them, whatever an update left.
fn reset_versions(fakes: &Path, rows: &[&Row]) {
    let write = |name: &str, text: &str| {
        let path = fakes.join("fake").join(name);
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    };
    let (mut launches, mut versions) = (String::new(), String::new());
    for Row {
        harness,
        version,
        latest,
        updater_waits,
        ..
    } in rows
    {
        if let Some(version) = version {
            versions.push_str(&format!("[{harness}]\nversion = \"{version}\"\n"));
        }
        if let Some(latest) = latest {
            launches.push_str(&format!(
                "[[launch]]\nharness = \"{harness}\"\nargv = [\"update\"]\nscript = \"{harness}.zkfake\"\n"
            ));
            let script = if *updater_waits {
                "wait ctl\n".to_owned()
            } else {
                format!("version {latest}\nexit 0\n")
            };
            write(&format!("{harness}.zkfake"), &script);
        }
        match std::fs::remove_file(fakes.join("fake").join(format!("version.{harness}"))) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => panic!("forget the update of {harness}: {e}"),
            _ => {}
        }
    }
    write("plan.toml", &(launches + &versions));
}

/// The rows of scenario `id`; none in most.
pub fn rows(id: &str) -> Vec<Row> {
    let table = Fixture::raw(id);
    let rows = table.get("setup").and_then(toml::Value::as_array);
    rows.into_iter()
        .flatten()
        .map(|row| {
            let given = |key: &str| row.get(key).and_then(toml::Value::as_str).map(str::to_owned);
            let text = |key: &str| given(key).unwrap_or_else(|| panic!("{id}: [[setup]] has no {key}"));
            let state = json!(text("status"));
            Row {
                env: text("env"),
                harness: text("harness"),
                state: serde_json::from_value(state).unwrap_or_else(|e| panic!("{id}: [[setup]] status: {e}")),
                version: given("version"),
                latest: given("latest"),
                updater_waits: given("updater").as_deref() == Some("waits"),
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
            if let Some(fakes) = &core.fakes {
                reset_versions(fakes, &own);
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
