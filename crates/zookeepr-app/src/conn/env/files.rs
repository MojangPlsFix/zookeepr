//! What the sidebar "Files and changes" asks of this core.

use serde_json::Value;
use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::{CHANGES_FILE, FILES_LIST};
use zookeepr_proto::notes::CHANGES_NOTES;

use super::{EnvConn, Pending, Update};
use crate::vm::files::ask::{Ask, refusal};

/// The core's answer to `ask`. It is read later, on a background thread: a diff can be megabytes.
pub(super) fn answered(ask: Ask, result: Result<Value, ErrorBody>) -> Update {
    let result = result.map_err(|err| refusal(&ask, err));
    Update::Files { ask, result }
}

impl EnvConn {
    /// Whether the core answers `files.*` and `changes.*`.
    pub fn shows_files(&self) -> bool {
        self.has_feature(FILES_LIST)
    }

    /// Whether the core keeps comments on the changes.
    pub fn has_comments(&self) -> bool {
        self.has_feature(CHANGES_NOTES)
    }

    /// Whether the core gives both sides of a changed file.
    pub fn has_versions(&self) -> bool {
        self.has_feature(CHANGES_FILE)
    }

    /// Sends `ask`, answered as [`Update::Files`] unless the connection ends before. False (nothing sent) without a live one.
    pub fn ask_files(&mut self, ask: Ask) -> bool {
        self.live_request(ask.method(), ask.params(), Pending::Files(ask))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zookeepr_proto::error::ErrorCode;
    use zookeepr_proto::msg::{DaemonMsg, Reply, Response};

    use super::super::Item;
    use super::super::tests::{last_request, live, ok, sent};
    use super::*;
    use crate::vm::files::ask::Call;

    fn read(path: &str) -> Ask {
        Ask {
            worktree: "w1".into(),
            serial: 4,
            call: Call::Read(path.into()),
        }
    }

    /// A server's answers are held to 4 KB a text and few rows; a file is longer, and is drawn without what hides.
    #[test]
    fn a_file_of_a_server_arrives_whole() {
        let (mut c, rx, link) = live();
        assert!(!c.ask_files(read("a")), "an older core");
        assert!(sent(&rx).is_empty());
        c.welcome.as_mut().expect("welcomed").features.push(FILES_LIST.into());
        c.spec.id = "ssh:build".into();
        assert!(c.ask_files(read("a")));
        let request = last_request(&rx);
        assert_eq!((request.m.as_str(), &request.p["path"]), ("files.read", &json!("a")));
        let whole = json!({ "kind": "text", "size": 1, "text": "x".repeat(1 << 20) });
        let updates = c.receive(link, ok(request.id, whole.clone()), 2, 2, |_| false);
        let ask = read("a");
        assert_eq!(updates, [Update::Files { ask, result: Ok(whole) }]);
    }

    #[test]
    fn a_refusal_says_why() {
        let (mut c, rx, link) = live();
        c.welcome.as_mut().expect("welcomed").features.push(FILES_LIST.into());
        c.ask_files(read("gone"));
        let id = last_request(&rx).id;
        let reply = Reply::Err(ErrorBody::new(ErrorCode::PathNotFound, "gone is not there"));
        let item = Item::Msg(DaemonMsg::Response(Response { id, reply }));
        let result = Err("gone is not there".to_owned());
        assert_eq!(
            c.on_item(link, item, 2),
            [Update::Files {
                ask: read("gone"),
                result
            }]
        );
    }
}
