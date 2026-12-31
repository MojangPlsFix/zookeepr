//! Which terminals of an environment stream to the window: the visible tab, the last ones behind it ([`AttachPlan`]), and one
//! that typed keys wait for.
//!
//! [`AttachPlan`]: crate::vm::attach_plan::AttachPlan

use serde_json::{Value, json};
use zookeepr_proto::msg::{DISPLAY_SET, TERMINAL_ATTACH};

use super::{EnvConn, Pending};

impl EnvConn {
    /// Makes `terminal` the visible tab (or none): attaches it as the size owner at `grid`, detaches the LRU's
    /// overflow but for those that `stay`. Returns the tabs whose mirrors are to be dropped.
    pub fn show(&mut self, terminal: Option<&str>, grid: (u16, u16), stay: impl Fn(&str) -> bool) -> Vec<String> {
        self.taken = None;
        let step = match terminal {
            Some(id) => self.plan.show(id, stay),
            None => self.plan.hide(stay),
        };
        for id in &step.detach {
            if let Some(stream) = self.stream_of(id) {
                self.streams.remove(&stream);
                if let Some(wire) = self.wire() {
                    wire.close(stream);
                }
            }
        }
        if let Some(id) = step.attach {
            self.attach(&id, grid);
        }
        step.detach
    }

    /// Attaches `terminal` at `grid` behind the visible tab, for the keys that wait to go into it.
    pub fn show_behind(&mut self, terminal: &str, grid: (u16, u16)) {
        if self.plan.behind(terminal) {
            self.attach(terminal, grid);
        }
    }

    /// The window no longer shows this environment (another one is selected, or the window closed): every attached
    /// tab but those that `stay` is detached (`CLOSE`) and forgotten, so the next [`EnvConn::show`] attaches it again and its
    /// paint fills a fresh mirror (D8: the app attaches only to the terminals it shows). Returns the tabs whose mirrors are to
    /// be dropped.
    pub fn detach_all(&mut self, stay: impl Fn(&str) -> bool) -> Vec<String> {
        self.taken = None;
        let gone = self.plan.leave(stay);
        for id in &gone {
            if let Some(stream) = self.stream_of(id) {
                self.streams.remove(&stream);
                if let Some(wire) = self.wire() {
                    wire.close(stream);
                }
            }
        }
        gone
    }

    pub(super) fn attach(&mut self, id: &str, grid: (u16, u16)) {
        self.sync_grid(grid);
        let params = json!({ "id": id, "cols": grid.0, "rows": grid.1, "owner": true });
        let request = self.next_id;
        let pending = Pending::Attach {
            terminal: id.to_owned(),
            request,
        };
        if self.live_request(TERMINAL_ATTACH, params, pending) {
            self.attaching.insert(id.to_owned(), request);
        }
    }

    /// The grid the app shows terminals at is the one `display.set` reports, so a spawn with no app attached
    /// starts at it (AC-AGENT-34): a changed grid is sent before the attach that uses it. Without a live
    /// connection it goes out with the next `welcome`.
    fn sync_grid(&mut self, grid: (u16, u16)) {
        let grid = [grid.0, grid.1];
        if self.display.grid == grid {
            return;
        }
        self.display.grid = grid;
        let display = serde_json::to_value(&self.display).unwrap_or(Value::Null);
        self.live_request(DISPLAY_SET, display, Pending::Fire(DISPLAY_SET));
    }

    /// A new connection is subscribed: the visible tab is attached again (its paint replaces the frozen mirror).
    pub fn resync(&mut self, grid: (u16, u16)) -> Vec<String> {
        let step = self.plan.resync();
        if let Some(id) = step.attach {
            self.attach(&id, grid);
        }
        step.detach
    }
}
