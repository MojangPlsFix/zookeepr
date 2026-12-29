//! Which harnesses are being updated, and which are just being started or looked at. An updater replaces the files a
//! running agent loads, so they exclude each other: a start holds [`Starting`] until its terminal is listed as running,
//! a look [`Looking`] until the version was read, an update [`Updating`] until it was read again.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use zookeepr_proto::error::{ErrorBody, ErrorCode};

use crate::agent::harness::Harness;

#[derive(Debug, Default)]
struct State {
    updating: Vec<Harness>,
    /// One entry per start under way.
    starting: Vec<Harness>,
    /// One entry per look under way.
    looking: Vec<Harness>,
    closed: bool,
}

/// The gate of one environment's core.
#[derive(Debug, Default)]
pub struct Gate {
    state: Mutex<State>,
    freed: Condvar,
}

/// A start under way.
#[derive(Debug)]
pub struct Starting(Arc<Gate>, Harness);

/// A look at an installed harness under way, which runs its `--version`.
#[derive(Debug)]
pub struct Looking(Arc<Gate>, Harness);

/// An update under way.
#[derive(Debug)]
pub struct Updating(Arc<Gate>, Harness);

/// Why an agent does not start: its harness is being updated.
fn being_updated(harness: Harness) -> ErrorBody {
    ErrorBody::new(ErrorCode::Busy, format!("{} is being updated", harness.name()))
        .with_hint("start it again when the update is done: zookeepr agent update --check")
}

impl Gate {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `busy` while `harness` is being updated.
    pub fn check(&self, harness: Harness) -> Result<(), ErrorBody> {
        if self.lock().updating.contains(&harness) {
            return Err(being_updated(harness));
        }
        Ok(())
    }

    /// Takes the start of an agent of `harness`: no update of it begins until the guard is gone.
    pub fn start(self: &Arc<Self>, harness: Harness) -> Result<Starting, ErrorBody> {
        let mut state = self.lock();
        if state.updating.contains(&harness) {
            return Err(being_updated(harness));
        }
        state.starting.push(harness);
        Ok(Starting(Arc::clone(self), harness))
    }

    /// Takes a look at `harness`: its update waits for the guard's end. `None` while it is being updated.
    pub fn look(self: &Arc<Self>, harness: Harness) -> Option<Looking> {
        let mut state = self.lock();
        if state.updating.contains(&harness) {
            return None;
        }
        state.looking.push(harness);
        Some(Looking(Arc::clone(self), harness))
    }

    /// Takes the update of `harness`, once the looks at it that are under way have ended: no agent of it starts until
    /// the guard is gone. `busy` while another update of it runs or an agent of it is being started, `unavailable`
    /// once closed.
    pub fn update(self: &Arc<Self>, harness: Harness) -> Result<Updating, ErrorBody> {
        let name = harness.name();
        let mut state = self.lock();
        if state.closed {
            return Err(ErrorBody::new(ErrorCode::Unavailable, "the core is shutting down"));
        }
        if state.updating.contains(&harness) {
            return Err(ErrorBody::new(
                ErrorCode::Busy,
                format!("{name} is being updated already"),
            ));
        }
        if state.starting.contains(&harness) {
            return Err(ErrorBody::new(
                ErrorCode::Busy,
                format!("an agent of {name} is just being started"),
            ));
        }
        state.updating.push(harness);
        drop(
            self.freed
                .wait_while(state, |state| state.looking.contains(&harness))
                .unwrap_or_else(PoisonError::into_inner),
        );
        Ok(Updating(Arc::clone(self), harness))
    }

    pub fn updating(&self, harness: Harness) -> bool {
        self.lock().updating.contains(&harness)
    }

    /// No update begins from now on; returns once none runs or `within` has passed.
    pub fn close(&self, within: Duration) {
        let mut state = self.lock();
        state.closed = true;
        let waited = self
            .freed
            .wait_timeout_while(state, within, |state| !state.updating.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        if waited.1.timed_out() {
            tracing::warn!("an agent update still runs at the core's end");
        }
    }
}

/// Removes one `harness` of `list`.
fn drop_one(list: &mut Vec<Harness>, harness: Harness) {
    if let Some(at) = list.iter().position(|other| *other == harness) {
        list.swap_remove(at);
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        drop_one(&mut self.0.lock().starting, self.1);
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        drop_one(&mut self.0.lock().looking, self.1);
        self.0.freed.notify_all();
    }
}

impl Drop for Updating {
    fn drop(&mut self) {
        drop_one(&mut self.0.lock().updating, self.1);
        self.0.freed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: Harness = Harness::Test;

    /// Another one, whichever the table has.
    fn other() -> Harness {
        crate::agent::harness::supported().next().expect("a harness")
    }

    #[test]
    fn a_start_and_an_update_of_one_harness_exclude_each_other() {
        let gate = Arc::new(Gate::default());
        let (one, two) = (gate.start(H).unwrap(), gate.start(H).unwrap());
        assert_eq!(gate.update(H).unwrap_err().code, ErrorCode::Busy);
        drop(one);
        assert!(gate.update(H).is_err(), "the other start still counts");
        drop(two);

        let update = gate.update(H).unwrap();
        assert!(gate.updating(H));
        let refused = gate.start(H).unwrap_err();
        assert_eq!(refused.code, ErrorCode::Busy);
        assert_eq!(refused.message, "Test Harness is being updated");
        assert_eq!(gate.check(H).unwrap_err().code, ErrorCode::Busy);
        assert!(gate.update(H).unwrap_err().message.contains("already"));
        // Another harness is another matter.
        assert!(gate.check(other()).is_ok() && !gate.updating(other()));
        drop(gate.start(other()).unwrap());
        drop(gate.update(other()).unwrap());
        drop(update);
        assert!(gate.check(H).is_ok() && gate.start(H).is_ok());
    }

    #[test]
    fn an_update_waits_for_the_looks_under_way_and_lets_none_begin() {
        let gate = Arc::new(Gate::default());
        let (one, two) = (gate.look(H).unwrap(), gate.look(H).unwrap());
        let _other = gate.look(other()).unwrap();
        let (began, begins) = std::sync::mpsc::channel();
        let updating = Arc::clone(&gate);
        let update = std::thread::spawn(move || {
            let update = updating.update(H).unwrap();
            began.send(()).unwrap();
            update
        });
        while !gate.updating(H) {
            std::thread::yield_now();
        }
        assert!(gate.look(H).is_none(), "its files are about to be replaced");
        drop(one);
        assert!(
            begins.recv_timeout(Duration::from_millis(50)).is_err(),
            "one still looks"
        );
        drop(two);
        begins.recv_timeout(Duration::from_secs(30)).unwrap();
        drop(update.join().unwrap());
        assert!(gate.look(H).is_some());
    }

    #[test]
    fn closing_waits_for_a_running_update_and_lets_none_begin() {
        let gate = Arc::new(Gate::default());
        let update = gate.update(H).unwrap();
        let closing = Arc::clone(&gate);
        let closed = std::thread::spawn(move || {
            closing.close(Duration::from_secs(30));
            !closing.updating(H)
        });
        while !gate.lock().closed {
            std::thread::yield_now();
        }
        assert_eq!(gate.update(other()).unwrap_err().code, ErrorCode::Unavailable);
        drop(update);
        assert!(closed.join().unwrap(), "it returned before the update ended");
    }
}
