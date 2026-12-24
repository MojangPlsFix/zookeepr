//! The requests only some cores take (`welcome.features`): offered only where they are listed.

use serde_json::json;
use zookeepr_proto::agent::AGENT_MARK_UNREAD;
use zookeepr_proto::mgmt::CORE_STOP_RESUME;
use zookeepr_proto::terminal::TERMINAL_PUT_FILE;

use super::{EnvConn, Pending};

impl EnvConn {
    /// Whether the core takes `terminal.put_file` (`welcome.features`): only then is a clipboard image put there.
    pub fn takes_files(&self) -> bool {
        self.has_feature(TERMINAL_PUT_FILE)
    }

    /// Whether the core takes `agent.mark_unread`: only then is it offered.
    pub fn marks_unread(&self) -> bool {
        self.has_feature(AGENT_MARK_UNREAD)
    }

    /// Whether the core resumes at the next start what [`EnvConn::stop_core`] ends (AC-MODAL-40): it knows the wish, and
    /// `[resume]` is on. An older core stops everything for good.
    pub fn resumes_stopped(&self) -> bool {
        self.has_feature(CORE_STOP_RESUME) && self.settings.as_ref().is_none_or(|s| s.resume.enabled)
    }

    pub(super) fn has_feature(&self, name: &str) -> bool {
        self.welcome
            .as_ref()
            .is_some_and(|w| w.features.iter().any(|f| f == name))
    }

    /// `agent.mark_unread {id}`; the core's `status` event moves the row. False without a live connection.
    pub fn mark_unread(&mut self, terminal: &str) -> bool {
        self.live_request(
            AGENT_MARK_UNREAD,
            json!({ "id": terminal }),
            Pending::Fire(AGENT_MARK_UNREAD),
        )
    }

    /// `terminal.put_file {id, name, data}` of an image pasted into `terminal` (`data` already base64); the answer
    /// comes as [`Update::FilePut`]. False (nothing sent) without a live connection.
    pub fn put_file(&mut self, terminal: &str, name: &str, data: String) -> bool {
        let params = json!({ "id": terminal, "name": name, "data": data });
        let pending = Pending::PutFile {
            terminal: terminal.to_owned(),
        };
        self.live_request(TERMINAL_PUT_FILE, params, pending)
    }
}
