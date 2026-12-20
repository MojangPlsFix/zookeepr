//! The image pastes in flight (`ui/root/paste.rs` runs them): each paste is its own upload, from the PNG encoding
//! through `terminal.put_file` to the core's answer, so a second image pasted into a tab while the first is still
//! out is neither dropped nor answered by the first one's reply. The core answers a tab's puts by terminal only;
//! one connection answers them in the order they went out, so an answer settles that tab's oldest put.

/// One image paste: its tab, whether its put went out, and what runs it (`T`, the UI's task).
struct Upload<T> {
    id: u64,
    tab: String,
    sent: bool,
    task: Option<T>,
}

/// The image pastes in flight, oldest first.
pub struct Uploads<T> {
    next: u64,
    list: Vec<Upload<T>>,
}

impl<T> Default for Uploads<T> {
    fn default() -> Self {
        Uploads {
            next: 0,
            list: Vec::new(),
        }
    }
}

impl<T> Uploads<T> {
    /// A new paste into `tab`, encoding: its id.
    pub fn start(&mut self, tab: &str) -> u64 {
        let id = self.next;
        self.next += 1;
        self.list.push(Upload {
            id,
            tab: tab.to_owned(),
            sent: false,
            task: None,
        });
        id
    }

    /// Keeps `task`, which runs upload `id`, until the upload ends.
    pub fn hold(&mut self, id: u64, task: T) {
        if let Some(upload) = self.list.iter_mut().find(|u| u.id == id) {
            upload.task = Some(task);
        }
    }

    /// The tab of upload `id`, encoded and about to be sent; `None` once it ended.
    pub fn tab(&self, id: u64) -> Option<&str> {
        self.list.iter().find(|u| u.id == id).map(|u| u.tab.as_str())
    }

    /// Upload `id`'s put went out: it now waits for the core's answer.
    pub fn sent(&mut self, id: u64) {
        if let Some(upload) = self.list.iter_mut().find(|u| u.id == id) {
            upload.sent = true;
        }
    }

    /// Upload `id` ended before its put went out (the encoding failed, no connection): its task, to finish.
    pub fn failed(&mut self, id: u64) -> Option<T> {
        let at = self.list.iter().position(|u| u.id == id)?;
        self.list.remove(at).task
    }

    /// The core answered a put of `tab`: its oldest sent upload ends (its task is dropped). Pastes still encoding
    /// are untouched.
    pub fn answered(&mut self, tab: &str) {
        if let Some(at) = self.list.iter().position(|u| u.sent && u.tab == tab) {
            self.list.remove(at);
        }
    }

    /// Whether upload `id`'s put is out and unanswered.
    pub fn waiting(&self, id: u64) -> bool {
        self.list.iter().any(|u| u.id == id && u.sent)
    }

    /// Whether any put is out and unanswered.
    pub fn any_waiting(&self) -> bool {
        self.list.iter().any(|u| u.sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A first image's answer arriving while a second image of the same tab is still encoding leaves the second
    /// running; each answer settles the oldest sent put of its own tab.
    #[test]
    fn an_answer_settles_only_its_tabs_oldest_sent_upload() {
        let mut ups: Uploads<&str> = Uploads::default();
        let first = ups.start("t_1");
        ups.hold(first, "first");
        ups.sent(first);
        let second = ups.start("t_1");
        ups.hold(second, "second");
        let other = ups.start("t_2");
        ups.sent(other);
        assert!(ups.waiting(first) && !ups.waiting(second));
        ups.answered("t_1");
        assert!(!ups.waiting(first));
        assert_eq!(ups.tab(first), None);
        assert_eq!(
            ups.tab(second),
            Some("t_1"),
            "the encoding paste survives the first answer"
        );
        ups.sent(second);
        assert!(ups.waiting(second) && ups.waiting(other));
        ups.answered("t_2");
        assert!(!ups.waiting(other) && ups.waiting(second));
        assert!(ups.any_waiting());
        ups.answered("t_1");
        assert!(!ups.any_waiting());
        // An answer with nothing out changes nothing.
        let third = ups.start("t_1");
        ups.answered("t_1");
        assert_eq!(ups.tab(third), Some("t_1"));
    }

    /// A paste that never went out ends with its task handed back; one already ended hands back nothing.
    #[test]
    fn a_failed_upload_hands_back_its_task() {
        let mut ups: Uploads<&str> = Uploads::default();
        let id = ups.start("t_1");
        ups.hold(id, "task");
        let kept = ups.start("t_1");
        assert_eq!(ups.failed(id), Some("task"));
        assert_eq!(ups.failed(id), None);
        assert_eq!(ups.tab(id), None);
        assert_eq!(ups.tab(kept), Some("t_1"));
        assert!(!ups.any_waiting());
    }
}
