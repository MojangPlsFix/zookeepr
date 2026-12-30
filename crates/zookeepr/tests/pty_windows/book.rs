//! The records of the terminals under test.

use std::sync::Mutex;

use zookeepr::term::Records;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{AgentStatus, EnvPath, TermId, TermState, TerminalRec};

/// The terminals' records, in memory.
#[derive(Default)]
pub struct Book(Mutex<Vec<TerminalRec>>);

impl Book {
    fn edit(&self, id: &TermId, change: impl FnOnce(&mut TerminalRec)) -> Result<(), ErrorBody> {
        let mut recs = self.0.lock().unwrap();
        let rec = recs
            .iter_mut()
            .find(|rec| rec.id == *id)
            .ok_or_else(|| ErrorBody::new(ErrorCode::TerminalNotFound, format!("no terminal {id}")))?;
        change(rec);
        Ok(())
    }
}

impl Records for Book {
    fn place(&self, _: &str) -> zookeepr_proto::variables::Place {
        Default::default()
    }

    fn terminals(&self) -> Vec<TerminalRec> {
        self.0.lock().unwrap().clone()
    }

    fn update_all(&self, change: &mut dyn FnMut(&mut TerminalRec) -> bool) -> Result<(), ErrorBody> {
        self.0.lock().unwrap().iter_mut().for_each(|rec| _ = change(rec));
        Ok(())
    }

    fn add(&self, rec: TerminalRec) -> Result<EnvPath, ErrorBody> {
        let worktree = rec.worktree.clone();
        self.0.lock().unwrap().push(rec);
        Ok(worktree)
    }

    fn remove(&self, id: &TermId) -> Result<(), ErrorBody> {
        self.edit(id, |_| {})?;
        self.0.lock().unwrap().retain(|rec| rec.id != *id);
        Ok(())
    }

    fn close(&self, id: &TermId, _: u64) -> Result<(), ErrorBody> {
        self.remove(id)
    }

    fn end(&self, id: &TermId, state: TermState) -> Result<(), ErrorBody> {
        self.edit(id, |rec| {
            if rec.state == TermState::Running {
                rec.state = state;
            }
        })
    }

    fn update(&self, id: &TermId, change: &mut dyn FnMut(&mut TerminalRec)) -> Result<(), ErrorBody> {
        self.edit(id, change)
    }

    fn set_cwd(&self, _: &TermId, _: &str) {}

    fn command_finished(&self, _: &TermId) {}

    fn set_title(&self, id: &TermId, title: Option<&str>) -> Result<(), ErrorBody> {
        self.edit(id, |rec| rec.title_user = title.map(str::to_owned))
    }

    fn move_to(&self, id: &TermId, _: usize) -> Result<(), ErrorBody> {
        self.edit(id, |_| {})
    }

    fn move_to_worktree(&self, id: &TermId, worktree: &EnvPath) -> Result<(), ErrorBody> {
        self.edit(id, |rec| rec.worktree.clone_from(worktree))
    }

    fn set_status(&self, id: &TermId, status: &AgentStatus) {
        let _ = self.edit(id, |rec| rec.status = status.clone());
    }

    // Only Unix Codex panes report a session id.
    fn set_session(&self, _: &TermId, _: &str) {}
}
