//! A shell in the visible tab works off what is typed at its own speed: PowerShell draws the line anew after every key, and a
//! busy computer once took two seconds for each, with nothing lost. So the wait for a shell ends when its screen stands still,
//! which is what a lost key looks like, and not after a fixed time.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{AppDriver, PROBES};
use crate::PATIENCE;

/// However much it moves, a shell is not waited for longer.
const SLOWEST: Duration = Duration::from_secs(80);

/// How long a screen has shown the same.
struct Still {
    began: Instant,
    since: Instant,
    screen: Value,
}

impl Still {
    fn new(now: Instant) -> Still {
        Still {
            began: now,
            since: now,
            screen: Value::Null,
        }
    }

    /// It shows `screen` at `now`; why it is not waited for any longer.
    fn over(&mut self, screen: &Value, now: Instant) -> Option<String> {
        if self.screen != *screen {
            (self.screen, self.since) = (screen.clone(), now);
        }
        let (still, all) = (now - self.since, now - self.began);
        if still >= PATIENCE {
            return Some(format!("the screen has not changed for {still:?}"));
        }
        (all >= SLOWEST).then(|| format!("the screen still changes after {all:?}"))
    }
}

impl AppDriver {
    /// Every invariant, plus the input probe: when the visible tab is a running shell with nothing over it, a
    /// marker typed into it is echoed on its input line (the last line on screen), and erased from it again.
    /// Journey helpers call it after each navigation; returns the settled state.
    ///
    /// The input line, not the whole screen: a shell still running its startup files (Ubuntu's once-a-day MOTD in
    /// a fresh WSL distro) lets the terminal echo the typed-ahead marker into that output, where no backspace
    /// reaches it; its line editor then shows the marker on the prompt's line once it starts.
    #[track_caller]
    pub fn check_invariants(&mut self) -> Value {
        let state = self.settle_invariants("check_invariants");
        let facts = &state["facts"];
        let Some(active) = facts["active"]["id"].as_str() else {
            return state;
        };
        let shell = facts["terminals"]
            .as_array()
            .and_then(|ts| ts.iter().find(|t| t["id"] == active))
            .is_some_and(|t| t["kind"] == "shell" && t["running"] == true);
        let covered = ["palette", "menu", "dialog"].iter().any(|of| !state[of].is_null());
        if !shell || covered || facts["phase"] != "connected" || state["window_open"] != true {
            return state;
        }
        let marker = format!("zkprobe{}", PROBES.fetch_add(1, Ordering::Relaxed) + 1);
        let echoed = |state: &Value| {
            state["screen"]
                .as_array()
                .and_then(|lines| lines.last())
                .and_then(Value::as_str)
                .is_some_and(|line| line.contains(&marker))
        };
        self.request(json!({"cmd": "type", "text": marker}));
        self.until_shell(&format!("the visible tab {active} echoes {marker}"), |s| echoed(s));
        let erase = vec!["backspace"; marker.len()].join(" ");
        self.request(json!({"cmd": "keys", "keys": erase}));
        self.until_shell(&format!("the visible tab {active} erases {marker}"), |s| !echoed(s))
    }

    /// Queries until `holds` of what a shell shows; fails with `what` once its screen stands still for [`PATIENCE`].
    #[track_caller]
    pub fn until_shell(&mut self, what: &str, holds: impl Fn(&Value) -> bool) -> Value {
        let mut still = Still::new(Instant::now());
        loop {
            let state = self.query();
            if holds(&state) {
                return state;
            }
            if let Some(why) = still.over(&state["screen"], Instant::now()) {
                panic!("{what}: {why}; last state {state:#}");
            }
            self.idle();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The gaps between the letters of CI run 52877546223, in ms; and a key that is lost.
    #[test]
    fn a_slow_shell_is_waited_for_and_one_that_stands_still_is_not() {
        let start = Instant::now();
        let mut still = Still::new(start);
        let mut now = start;
        for (letter, gap) in [
            1_137, 1_595, 1_520, 1_687, 2_406, 2_982, 1_981, 2_275, 2_279, 1_586, 2_000, 2_000,
        ]
        .into_iter()
        .enumerate()
        {
            now += Duration::from_millis(gap);
            assert_eq!(still.over(&json!([letter]), now), None);
        }
        assert!(now - start > PATIENCE);
        let last = json!([11]);
        assert_eq!(still.over(&last, now + PATIENCE - Duration::from_millis(1)), None);
        assert!(
            still
                .over(&last, now + PATIENCE)
                .is_some_and(|why| why.contains("not changed"))
        );
    }

    #[test]
    fn a_screen_that_never_rests_is_not_waited_for_without_end() {
        let start = Instant::now();
        let mut still = Still::new(start);
        let over = (0..200).find(|s| still.over(&json!(s), start + Duration::from_secs(*s)).is_some());
        assert_eq!(over, Some(SLOWEST.as_secs()));
    }
}
