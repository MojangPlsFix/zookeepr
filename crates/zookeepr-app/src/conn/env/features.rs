//! The requests only some cores take (`welcome.features`): offered only where they are listed.

use serde_json::{Value, json};
use zookeepr_proto::agent::{AGENT_MARK_UNREAD, AGENT_RESTART};
use zookeepr_proto::closed::TERMINAL_CLOSED;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::FILES_ICON;
use zookeepr_proto::mgmt::CORE_STOP_RESUME;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::TERMINAL_JOBS;
use zookeepr_proto::picture::{PictureKey, TERMINAL_PICTURE, TerminalPicture};
use zookeepr_proto::since::WHEEL;
use zookeepr_proto::terminal::{
    TERMINAL_CLEAR, TERMINAL_LINE_EMPTY, TERMINAL_LOCATE, TERMINAL_PIN, TERMINAL_PUT_FILE, TERMINAL_PUT_PART,
    TERMINAL_UPDATE, TerminalFilesPut,
};
use zookeepr_proto::workspace::OWN_STYLES;

use super::{EnvConn, Pending, Update, params};
use crate::vm::files::ask::{Ask, older_core};
use crate::vm::paste::send::Part;

/// The core's answer `value` to a part for `terminal`.
pub(super) fn part_put(terminal: String, value: Value) -> Update {
    let put = serde_json::from_value::<TerminalFilesPut>(value);
    Update::PartPut {
        terminal,
        result: put.map(|put| put.paths).map_err(|err| err.to_string()),
    }
}

/// What a request is told whose connection ended before its answer.
pub(super) const LINK_ENDED: &str = "the connection ended";

/// Why the core took no file. One that shuts down is busy with that alone, and the connection ends with it.
pub(super) fn not_put(err: ErrorBody) -> String {
    if err.code == ErrorCode::Busy {
        return LINK_ENDED.to_owned();
    }
    err.message
}

impl EnvConn {
    /// Whether the core takes `terminal.put_file` (`welcome.features`): only then is a clipboard image put there.
    pub fn takes_files(&self) -> bool {
        self.has_feature(TERMINAL_PUT_FILE)
    }

    /// Whether it is a server that runs Windows, as its core says (`welcome`: only a Windows one has no user number). It
    /// decides how that server's own terminals are written to, and nothing about this computer.
    pub fn windows_server(&self) -> bool {
        self.on_server() && self.welcome.as_ref().is_some_and(|w| w.env.uid.is_none())
    }

    /// Whether the core runs on Windows.
    pub fn on_windows(&self) -> bool {
        self.windows_server() || cfg!(windows) && self.spec.id == "native"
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

    /// Whether the core tells what runs in the background of its shells. One on Windows always did: it names that as the
    /// program in front.
    pub fn tells_jobs(&self) -> bool {
        self.has_feature(TERMINAL_JOBS) || (cfg!(windows) && self.spec.id == "native")
    }

    /// Whether the core knows `method`: one newer than the release before it does so only where it says so.
    pub(super) fn core_takes(&self, method: &str) -> bool {
        zookeepr_proto::since::feature(method).is_none_or(|feature| self.has_feature(feature))
    }

    /// What helps when `ask` was not sent because the core is too old for it.
    pub fn too_old(&self, ask: &Ask) -> Option<&'static str> {
        let old = self.admits() && !self.core_takes(ask.method());
        old.then(|| older_core(self.upgrade.banner().is_some()))
    }

    /// Whether the core keeps closed tabs and opens them again.
    pub fn keeps_closed(&self) -> bool {
        self.has_feature(TERMINAL_CLOSED)
    }

    /// What a `welcome` says the core has.
    pub(super) fn welcome_features(&mut self, features: &[String]) {
        self.state.set_features(features);
        if let Some(link) = &self.link {
            link.wire.takes_wheel(features.iter().any(|feature| feature == WHEEL));
        }
    }

    pub fn has_feature(&self, name: &str) -> bool {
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

    /// Whether the core takes `agent.restart`: only then is it offered.
    pub fn restarts_agents(&self) -> bool {
        self.has_feature(AGENT_RESTART)
    }

    /// `agent.restart {id, force}`; the core's `upsert`s tell of the end and the start.
    pub fn restart_agent(&mut self, terminal: &str, force: bool) -> bool {
        let pending = if force {
            Pending::Fire(AGENT_RESTART)
        } else {
            let terminal = terminal.to_owned();
            Pending::AgentRestart { terminal }
        };
        self.live_request(AGENT_RESTART, json!({ "id": terminal, "force": force }), pending)
    }

    /// `terminal.update {id, seen}`: the agent's result counts as looked at, as when its tab is shown. False without a live
    /// connection.
    pub fn mark_read(&mut self, terminal: &str) -> bool {
        self.live_request(
            TERMINAL_UPDATE,
            json!({ "id": terminal, "seen": true }),
            Pending::Fire(TERMINAL_UPDATE),
        )
    }

    /// Whether the core keeps the icon and colour of a worktree or tab: an older one would drop them in silence.
    pub fn keeps_styles(&self) -> bool {
        self.has_feature(OWN_STYLES)
    }

    /// Whether a picture chosen as an icon there comes over the connection. This computer's own is read from its disk.
    pub fn gives_icons(&self) -> bool {
        self.spec.id != EnvId::Native.to_string() && self.has_feature(FILES_ICON)
    }

    /// Whether a picture of this computer can be chosen as an icon there: a server cannot read it, and an older core of a distro
    /// cannot show it.
    pub fn takes_picture(&self) -> bool {
        match self.spec.id.parse() {
            Ok(EnvId::Native) => true,
            Ok(EnvId::Wsl(_)) => self.welcome.is_none() || self.gives_icons(),
            Ok(EnvId::Ssh(_)) | Err(_) => false,
        }
    }

    /// Whether the core keeps pins: an older one would drop the wish in silence.
    pub fn pins(&self) -> bool {
        self.has_feature(TERMINAL_PIN)
    }

    /// `terminal.update {id, pinned}`; the core's `upsert` moves the row. False without a live connection.
    pub fn pin(&mut self, terminal: &str, pinned: bool) -> bool {
        self.live_request(
            TERMINAL_UPDATE,
            json!({ "id": terminal, "pinned": pinned }),
            Pending::Fire(TERMINAL_UPDATE),
        )
    }

    /// `terminal.line_empty {id}`: the messages that wait there go in. False without a live connection.
    pub fn line_empty(&mut self, terminal: &str) -> bool {
        self.live_request(
            TERMINAL_LINE_EMPTY,
            json!({ "id": terminal }),
            Pending::Fire(TERMINAL_LINE_EMPTY),
        )
    }

    /// Whether the core can take the history of a terminal away.
    pub fn clears(&self) -> bool {
        self.has_feature(TERMINAL_CLEAR)
    }

    /// `terminal.clear {id}`: what stood there goes with the terminal's own output. False without a live connection.
    pub fn clear(&mut self, terminal: &str) -> bool {
        self.live_request(TERMINAL_CLEAR, json!({ "id": terminal }), Pending::Fire(TERMINAL_CLEAR))
    }

    /// `terminal.locate`: which file one of `names` stands for that `terminal` shows; the answer comes as
    /// [`Update::Located`]. False (nothing sent) without a live connection, and to a core that cannot tell.
    pub fn locate(&mut self, terminal: &str, names: Vec<String>) -> bool {
        let params = json!({ "id": terminal, "names": names });
        let pending = Pending::Locate {
            terminal: terminal.to_owned(),
            names,
        };
        self.live_request(TERMINAL_LOCATE, params, pending)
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

    /// `terminal.picture`: the bytes from `from` on of picture `key`, which `terminal` shows; the answer comes as
    /// [`Update::Picture`]. False (nothing sent) without a live connection.
    pub fn ask_picture(&mut self, terminal: &str, key: PictureKey, from: u32) -> bool {
        let Ok(id) = terminal.parse() else { return false };
        let ask = params(TerminalPicture { id, key, from });
        self.live_request(TERMINAL_PICTURE, ask, Pending::Picture { key })
    }

    /// `terminal.put_part` of `part` for `terminal`; the answer comes as [`Update::PartPut`]. False (nothing sent) without
    /// a live connection.
    pub fn put_part(&mut self, terminal: &str, part: Part) -> bool {
        let mut params = json!({ "id": terminal, "data": part.data, "last": part.last });
        if let Some(total) = part.total {
            params["total"] = total.into();
        }
        if let Some(name) = part.name {
            params["name"] = name.into();
        }
        let pending = Pending::PutPart {
            terminal: terminal.to_owned(),
        };
        self.live_request(TERMINAL_PUT_PART, params, pending)
    }
}
