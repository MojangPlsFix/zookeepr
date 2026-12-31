//! He does this and that at random, and at random something comes by itself. Two rules hold at every step: what he does
//! happens, and nothing else takes the front or the keys from what is his.

use gpui::FocusHandle;
use zookeepr_testkit::Rng;

use super::*;

const SEEDS: std::ops::Range<u64> = 0..4;
const STEPS: usize = 60;

/// Rows of [`OVERLAYS`]: what he opens, and whether he writes there.
const OPENS: [(usize, bool); 10] = [
    (0, true),
    (1, true),
    (2, true),
    (3, false),
    (4, true),
    (7, false),
    (8, false),
    (9, false),
    (10, false),
    (11, true),
];

#[derive(Clone, PartialEq)]
struct Shown {
    /// The rows of [`OVERLAYS`] that are open, with what is written in them.
    open: Vec<(usize, String)>,
    dialog: bool,
    active: Option<String>,
    focused: Option<FocusHandle>,
}

struct Walk {
    repo: Repo,
    tabs: Tabs,
    rng: Rng,
    trail: Vec<String>,
    /// The field he has written in since he went somewhere.
    wrote: Option<FocusHandle>,
    /// How long ago he typed.
    quiet: Duration,
    /// The cores tell of sessions that wait for his answer.
    asks: bool,
}

impl Walk {
    fn shown(&mut self) -> Shown {
        let focused = root(&mut self.repo, |_, window, cx| window.focused(cx));
        let terminal = self.in_terminal();
        self.repo.app.read(|r, cx| Shown {
            open: OPENS
                .iter()
                .filter_map(|&(row, _)| {
                    let text = OVERLAYS[row].2(r, cx)?;
                    // The filter is there always, and its text is his once he is in it. Nor is the line that finds in a terminal
                    // more than a part of it while the keyboard is not there.
                    (row != 11 && (row != 10 || !terminal)).then_some((row, text))
                })
                .collect(),
            dialog: r.dialog(cx).is_some(),
            active: r.active_tab().map(str::to_owned),
            focused,
        })
    }

    fn pick(&mut self, n: usize) -> usize {
        usize::try_from(self.rng.below(n as u64)).expect("small")
    }

    fn any_tab(&mut self) -> String {
        let at = self.pick(3);
        [&self.tabs.here, &self.tabs.there, &self.tabs.far][at].clone()
    }

    fn says(&self) -> String {
        self.trail.join("\n  ")
    }

    /// He types a letter: it goes where the keyboard is, and nothing moves.
    fn types(&mut self) {
        let before = self.shown();
        self.repo.app.driver.type_text("e");
        let after = self.shown();
        assert!(
            after.active == before.active && after.focused == before.focused,
            "a letter moves nothing:\n  {}",
            self.says()
        );
        for ((row, was), (_, is)) in before.open.iter().zip(&after.open) {
            // The palettes, where the keyboard is in the query.
            if *row < 3 || *row == 4 {
                assert_eq!(*is, format!("{was}e"), "{}:\n  {}", OVERLAYS[*row].0, self.says());
            }
        }
        let told = notice(&mut self.repo.app).is_some_and(|told| told.contains("were not used"));
        assert!(!told, "his keys were dropped:\n  {}", self.says());
        self.quiet = Duration::ZERO;
        if !self.in_terminal() {
            self.wrote = after.focused;
        }
    }

    fn in_terminal(&mut self) -> bool {
        crate::pal::terminal_focused(&mut self.repo.app.driver)
    }

    /// He opens something, and writes in it where one can.
    fn opens(&mut self) {
        let (row, writes) = OPENS[self.pick(OPENS.len())];
        self.trail.push(format!("he opens {}", OVERLAYS[row].0));
        self.repo.app.driver.keys("escape escape escape");
        self.quiet = Duration::from_secs(60);
        // A question that waited for that takes every key until he answers it.
        if self.shown().dialog {
            self.repo.app.driver.keys("escape");
        }
        // The other project is a folder, which has no worktrees.
        if row == 2 && active(&mut self.repo.app).as_ref() == Some(&self.tabs.far) {
            return;
        }
        OVERLAYS[row].1(&mut self.repo);
        let there = self.repo.app.read(OVERLAYS[row].2);
        assert!(there.is_some(), "it did not open:\n  {}", self.says());
        if writes {
            self.types();
        }
    }

    /// He clicks a tab in the tray or on a notification, perhaps with something of a core's in the same moment.
    fn clicks(&mut self) {
        let tab = self.any_tab();
        let raced = self.pick(2) == 0;
        self.trail.push(format!("he clicks {tab}, raced: {raced}"));
        let action = Action::Tab {
            env: "native".to_owned(),
            tab: tab.clone(),
        };
        let errand = self.repo.app.read(|r, cx| r.tray_errand(action, cx)).expect("a tab");
        let other = self.tabs.there.clone();
        click(&mut self.repo, errand, raced.then_some(other));
        let after = self.shown();
        assert_eq!(after.active, Some(tab), "his click:\n  {}", self.says());
        // The line that finds in a terminal is a part of it.
        assert!(
            after.open.iter().all(|(row, _)| *row == 10),
            "something is over it:\n  {}",
            self.says()
        );
        assert!(
            after.dialog || self.in_terminal(),
            "without the keys:\n  {}",
            self.says()
        );
        self.wrote = None;
        self.quiet = Duration::from_secs(60);
    }

    /// Something comes by itself.
    fn comes(&mut self) {
        let before = self.shown();
        let tab = self.any_tab();
        let what = self.pick(5);
        self.trail.push(match what {
            0 | 1 => format!("a command asks for {tab}"),
            2 => "sessions wait for an answer, or no more".to_owned(),
            3 => "a command opens a tab and closes it".to_owned(),
            _ => "time goes on".to_owned(),
        });
        match what {
            0 | 1 => deliver(
                &mut self.repo,
                json!({"ev": "focus_requested", "seq": 1, "env": "native", "terminal": tab}),
            ),
            2 => {
                self.asks = !self.asks;
                if before.dialog {
                    // What he types over a question that goes is dropped: he has stopped.
                    self.quiet = Duration::from_secs(60);
                    self.repo.app.driver.advance(Duration::from_secs(2));
                }
                asks(&mut self.repo, self.asks);
            }
            3 => {
                let dir = self.repo.dir.to_str().expect("UTF-8").to_owned();
                let made = self.repo.home.cli(&["terminal", "new", "--cwd", &dir], &[]);
                let id = made["id"].as_str().expect("an id").to_owned();
                let listed = |a: &mut App| a.read(|r, _| r.terminals().iter().any(|t| t.id.as_str() == id));
                self.repo.app.wait("the new tab", listed);
                self.repo.home.cli(&["terminal", "close", &id, "--force"], &[]);
                self.repo.app.wait("its end", |a| !listed(a));
            }
            _ => {
                let ms = [300, 1_200, 4_000][self.pick(3)];
                self.quiet += Duration::from_millis(ms);
                self.repo.app.driver.advance(Duration::from_millis(ms));
            }
        }
        let after = self.shown();
        let his = !before.open.is_empty() || (self.wrote.is_some() && self.wrote == before.focused);
        let types = self.quiet < Duration::from_secs(1);
        // A question that opened by itself may go by itself.
        if (his || types) && !before.dialog {
            assert!(before.open == after.open, "what was open changed:\n  {}", self.says());
            assert!(!after.dialog, "a question came:\n  {}", self.says());
            assert_eq!(before.active, after.active, "the tab in front:\n  {}", self.says());
            assert!(
                before.focused == after.focused,
                "the keyboard moved:\n  {}",
                self.says()
            );
        }
    }

    fn step(&mut self) {
        match self.pick(10) {
            0 | 1 => self.opens(),
            2 => self.clicks(),
            3 | 4 => {
                self.trail.push("he types".to_owned());
                self.types();
            }
            5 => {
                self.trail.push("he presses Escape".to_owned());
                self.repo.app.driver.keys("escape");
                self.quiet = Duration::from_secs(60);
            }
            _ => self.comes(),
        }
    }
}

/// The click, which comes as a task as the tray's does; `raced`: a core asks for that tab in the same turn, before it.
fn click(repo: &mut Repo, errand: Errand, raced: Option<String>) {
    root(repo, |r, window, cx| {
        if let Some(tab) = raced {
            let event = json!({"ev": "focus_requested", "seq": 1, "env": "native", "terminal": tab});
            let event = serde_json::from_value(event).expect("an event");
            r.deliver(0, Item::Msg(DaemonMsg::Event(event)));
        }
        cx.spawn_in(window, async move |this, cx| {
            this.update_in(cx, |r, window, cx| r.run_errand(errand, window, cx))
                .expect("the window");
        })
        .detach();
    });
}

/// The core tells that sessions wait for an answer about an update, or that none does.
pub(super) fn asks(repo: &mut Repo, some: bool) {
    let round = json!({"harness": "claude", "round": 1, "name": "Claude Code", "phase": "asking", "from": "2.1.356", "to": "2.1.360", "sessions": 3});
    let rounds = if some { vec![round] } else { Vec::new() };
    deliver(
        repo,
        json!({"seq": 1, "ev": "core", "safe_mode": false, "persistence": "durable", "updates": rounds}),
    );
}

/// AC-FILES-39
#[test]
fn what_he_does_happens_and_nothing_else_takes_the_front_or_the_keys() {
    let (mut repo, mut tabs) = tabs();
    for seed in SEEDS {
        again(&mut repo, &tabs);
        let mut walk = Walk {
            repo,
            tabs,
            rng: Rng::new(seed),
            trail: vec![format!("seed {seed}")],
            wrote: None,
            quiet: Duration::ZERO,
            asks: false,
        };
        for _ in 0..STEPS {
            walk.step();
        }
        // What he typed last is over.
        walk.repo.app.driver.advance(Duration::from_secs(2));
        asks(&mut walk.repo, false);
        (repo, tabs) = (walk.repo, walk.tabs);
    }
}

/// AC-FILES-39: a question that becomes due while he writes in a field waits until he leaves it, however long he thinks and
/// whatever he closes meanwhile, and a notice says so.
#[test]
fn a_question_waits_until_he_leaves_his_field() {
    let (mut repo, _tabs) = tabs();
    let asked = |repo: &mut Repo| repo.app.read(|r, cx| r.dialog(cx).is_some());
    let told = |repo: &mut Repo| notice(&mut repo.app).is_some_and(|told| told.starts_with("A question waits for you"));
    for palette in [false, true] {
        repo.app.driver.advance(Duration::from_secs(3));
        repo.app.driver.keys("ctrl-shift-s").type_text("wo");
        if palette {
            repo.app.driver.advance(Duration::from_secs(3));
            repo.app.driver.keys("ctrl-shift-p");
        }
        asks(&mut repo, true);
        if palette {
            repo.app.driver.keys("escape");
        }
        repo.app.driver.advance(Duration::from_secs(3));
        assert!(!asked(&mut repo) && told(&mut repo), "over the palette: {palette}");
        repo.app.driver.type_text("rk");
        let filter = repo.app.read(|r, cx| r.projects().read(cx).tree().query().to_owned());
        assert_eq!(filter, "work");

        repo.app.driver.keys("escape escape").advance(Duration::from_secs(3));
        let state = (
            asked(&mut repo),
            notice(&mut repo.app),
            crate::pal::terminal_focused(&mut repo.app.driver),
        );
        assert_eq!(
            state,
            (true, None, false),
            "he left the filter, over the palette: {palette}"
        );
        asks(&mut repo, false);
        assert!(!asked(&mut repo));
    }
}

/// AC-FILES-39: the click on a notification counts as his, also where a core's news came in the same moment.
#[test]
fn a_click_behind_the_news_of_a_core_is_still_his() {
    let (mut repo, tabs) = tabs();
    repo.app.driver.keys("ctrl-shift-p").type_text("wo");
    let errand = there(&mut repo, &tabs).expect("a tab");
    click(&mut repo, errand, Some(tabs.far.clone()));
    assert_eq!(active(&mut repo.app).as_ref(), Some(&tabs.there));
    assert!(repo.app.read(|r, _| r.palette().is_none()));
}
