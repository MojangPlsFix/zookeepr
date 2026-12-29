//! What the user says of a tab: its name, its icon and colour, its place, that it is pinned, and what he saw of it (D39): a result is seen when its tab is looked at in any app, and `agent.mark_unread` takes that back.
//! A mark made on a visible tab is held (the record's `unread_hold`) until no app shows that tab any more, or an app goes to
//! it from another place; one made elsewhere is an ordinary unseen result.

use zookeepr_proto::msg::AppView;
use zookeepr_proto::terminal::TerminalUpdate;

use super::*;
use crate::model::Look;

impl Terminals {
    /// `terminal.update`: the user's title (an empty one clears it), the pin and the icon and colour of `look` show at once
    /// and are upserted; they and the new order persist.
    pub fn update(&self, params: &TerminalUpdate, look: Option<Look>) -> Result<(), ErrorBody> {
        if self.find(&params.id).is_err() && self.persisted(&params.id).is_none() {
            return Err(not_found(&params.id));
        }
        if let Some(order) = params.order {
            self.records.move_to(&params.id, order as usize)?;
        }
        if params.seen == Some(true) {
            self.release_hold(&params.id);
            self.seen(&params.id);
        }
        let title = params.title.as_deref();
        let title = title.map(|title| Some(title).filter(|title| !title.is_empty()));
        if title.is_none() && params.pinned.is_none() && look.is_none() {
            return Ok(());
        }
        if let Some(title) = title {
            self.records.set_title(&params.id, title)?;
        }
        if let Some(pinned) = params.pinned {
            self.pin(&params.id, pinned)?;
        }
        let mut style = None;
        if let Some(look) = look {
            self.records.update(&params.id, &mut |rec| {
                look.clone().apply(&mut rec.style);
                style = Some(rec.style.clone());
            })?;
        }
        self.changed(&params.id, |info| {
            if let Some(title) = title {
                info.user_title = title.map(str::to_owned);
            }
            info.pinned = params.pinned.unwrap_or(info.pinned);
            if let Some(style) = style {
                info.style = style;
            }
        });
        Ok(())
    }

    /// A pinned tab stands behind those that were pinned before it, at the left of its worktree's; one whose pin goes is the
    /// first of the others.
    fn pin(&self, id: &TerminalId, pinned: bool) -> Result<(), ErrorBody> {
        let mut changed = false;
        self.records.update(id, &mut |rec| {
            changed = rec.pinned != pinned;
            rec.pinned = pinned;
        })?;
        if !changed {
            return Ok(());
        }
        let records = self.records.terminals();
        let worktree = records.iter().find(|rec| rec.id == *id).map(|rec| &rec.worktree);
        let others = records
            .iter()
            .filter(|rec| rec.id != *id && Some(&rec.worktree) == worktree);
        self.records.move_to(id, others.filter(|rec| rec.pinned).count())
    }

    /// `terminal.update {worktree}`: the tab belongs to `worktree` from now on, behind its tabs.
    pub fn move_to_worktree(&self, id: &TerminalId, worktree: &EnvPath) -> Result<(), ErrorBody> {
        if self.settled(id).is_none() && self.persisted(id).is_none() {
            return Err(not_found(id));
        }
        self.records.move_to_worktree(id, worktree)?;
        self.changed(id, |info| info.worktree.clone_from(&worktree.0));
        Ok(())
    }

    /// Terminal `id`'s record changed on the disk: a live one's takes `change` too, and it is published.
    fn changed(&self, id: &TerminalId, change: impl FnOnce(&mut Info)) {
        let record = match self.find(id) {
            Ok(entry) => {
                let mut info = lock(&entry.info);
                change(&mut info);
                (!info.removed).then(|| records::record(&entry.id, &info, &self.facts))
            }
            Err(_) => self.persisted(id).map(|rec| records::dormant(&rec, &self.facts)),
        };
        if let Some(record) = record {
            self.host.publish(&records::upsert(&record));
        }
    }

    /// An app's new view (`app.view`) after `before`, its last on this connection: held marks of the tab it went to and of
    /// tabs no app shows any more are released, and the tab it shows in a focused window is seen.
    pub fn viewed(&self, before: Option<&AppView>, view: &AppView) {
        let shown = status::on_screen(view);
        let went = shown.filter(|_| before.is_some_and(|before| status::on_screen(before) != shown));
        for rec in self.records.terminals() {
            if rec.unread_hold && (went == Some(&rec.id) || !self.host.on_screen(&rec.id)) {
                self.release_hold(&rec.id);
            }
        }
        if let Some(id) = shown.filter(|_| view.focused) {
            self.seen(id);
        }
    }

    /// The entry of `id`, once no start is under way: a starting program's reports reach its record before its entry
    /// is listed, and a mark made then on the record alone would be lost to the entry.
    fn settled(&self, id: &TerminalId) -> Option<Arc<Entry>> {
        self.find(id).ok().or_else(|| {
            drop(lock(&self.lifecycle));
            self.find(id).ok()
        })
    }

    pub(super) fn release_hold(&self, id: &TerminalId) {
        if let Some(entry) = self.settled(id) {
            lock(&entry.info).marks.unread_hold = false;
        }
        report::store_release(&*self.records, id);
    }

    /// Terminal `id` was looked at: its latest result is seen (D39), live or a record of an earlier run.
    pub fn seen(&self, id: &TerminalId) {
        if let Some(entry) = self.settled(id) {
            let mut info = lock(&entry.info);
            if !info.removed && report::seen(&mut info, self.host.wall_ms()) {
                status_changed(id, &info.status, &*self.host, &*self.records);
            }
        } else if let Some(mut rec) = self.persisted(id)
            && !rec.unread_hold
            && status::apply(&mut rec.status, Event::Seen, true, 0)
        {
            status_changed(id, &rec.status, &*self.host, &*self.records);
        }
    }

    /// `agent.mark_unread`: terminal `id`'s finished, seen result is unseen again, durably, and published. It is no
    /// new report: nothing is raised. `conflict` while there is no finished turn to mark.
    pub fn mark_unread(&self, id: &TerminalId) -> Result<serde_json::Value, ErrorBody> {
        let entry = self.settled(id);
        let mut info = entry.as_ref().map(|entry| lock(&entry.info));
        let mut status = match &info {
            Some(info) if !info.removed => info.status.clone(),
            Some(_) => return Err(not_found(id)),
            None => self.persisted(id).ok_or_else(|| not_found(id))?.status,
        };
        let changed = status::mark_unread(&mut status).ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::Conflict,
                format!("terminal {id} has no finished turn to mark unread"),
            )
        })?;
        let hold = self.host.on_screen(id);
        self.records.update(id, &mut |rec| {
            rec.status.clone_from(&status);
            rec.unread_hold = hold;
        })?;
        if let Some(info) = &mut info {
            info.marks.unread_hold = hold;
            info.status.clone_from(&status);
        }
        if changed {
            status_changed(id, &status, &*self.host, &*self.records);
        }
        Ok(serde_json::json!({}))
    }
}
