//! The core's kept errors: read on connect and whenever the core says they changed; a Windows app also hands its own
//! to the distros' cores, so that an agent there finds them. Never to a server: they tell about this computer.

use serde_json::{Value, json};
use zookeepr_proto::errors::{ERRORS_APP, ERRORS_CLEAR, ERRORS_LIST, ErrorsList, KeptError};
use zookeepr_proto::model::EnvId;

use super::{EnvConn, Pending};

impl EnvConn {
    /// `errors.list {}`, answered as [`super::Update::Errors`]; nothing is sent to a core that keeps none.
    pub(super) fn read_errors(&mut self) {
        if self.has_feature(ERRORS_LIST) {
            self.request(ERRORS_LIST, json!({}), Pending::Errors);
        }
    }

    /// `errors.clear {}`: the core empties its list and says so.
    pub fn clear_errors(&mut self) {
        if self.has_feature(ERRORS_LIST) {
            self.live_request(ERRORS_CLEAR, json!({}), Pending::Fire(ERRORS_CLEAR));
        }
    }

    /// `errors.app` with the app's own errors to a distro that keeps some; the native core reads the app's file itself.
    pub fn send_app_errors(&mut self, errors: &[KeptError]) {
        match self.spec.id.parse() {
            Ok(EnvId::Wsl(_)) if self.has_feature(ERRORS_LIST) => {}
            Ok(EnvId::Wsl(_) | EnvId::Native | EnvId::Ssh(_)) | Err(_) => return,
        }
        let list = ErrorsList {
            errors: errors.to_vec(),
        };
        let params = serde_json::to_value(list).unwrap_or(Value::Null);
        self.live_request(ERRORS_APP, params, Pending::Fire(ERRORS_APP));
    }
}

#[cfg(test)]
#[path = "kept_tests.rs"]
mod tests;
