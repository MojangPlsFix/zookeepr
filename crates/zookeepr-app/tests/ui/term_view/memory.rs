//! Memory per hidden tab (M5.T1), measured on demand: `TABS` terminal views of a full-window agent screen over
//! 2,000 lines of coloured scrollback, each shown once (one paint) and hidden again, as the user steps through the
//! tabs. Hidden tabs keep their mirror (D8: the LRU parses on); what a hidden tab holds beyond it is its render
//! state and its paint cache. The delta of the app's private memory (`RssAnon`) from before the first tab is hidden
//! to after the last, divided by `TABS`, is the memory one hidden tab holds: once with every tab hidden for less than
//! 10 s (the fake clock stands still), once with each one hidden for more (it moves 11 s after each hide).
//!
//! `cargo test -p zookeepr-app --features ui-test --test ui -- --ignored --exact
//! term_view::memory::hidden_tab_memory_within_10_s --nocapture` (and `…_after_10_s`); one test per process, Linux.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui::{AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, Window, div};
use zookeepr_app::{ui::terminal_view::TerminalView, vm::keymap::Keymap};

use super::{Capture, Feed};
use crate::harness::{
    Backend,
    render::{Driver, new_context},
    scenario::Fixture,
};

const TABS: usize = 24;
/// About 130×48 cells at the default terminal font (PLAN §Performance budgets: measurement conditions).
const WINDOW: (f32, f32) = (1080.0, 860.0);
const HISTORY: usize = 2_000;

/// Only the shown view is in the tree, as in the work column.
struct Stack {
    views: Vec<Entity<TerminalView>>,
    shown: Rc<Cell<usize>>,
}

impl Render for Stack {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.views.get(self.shown.get()).cloned())
    }
}

/// One line of an agent-like screen: coloured words, bold runs and box drawing, `cols` wide.
fn line(n: usize, cols: usize) -> String {
    let mut out = format!("\x1b[38;5;{}m│ {n:>5} \x1b[0m", 30 + n % 200);
    let mut width = 9;
    let mut w = 0;
    while width + 8 < cols {
        let word = ["agent", "build", "tests", "diff", "patch", "review", "ok", "──"][(n + w) % 8];
        let style = if w % 5 == 0 { "\x1b[1m" } else { "" };
        out.push_str(&format!(
            "{style}\x1b[38;5;{}m{word}\x1b[0m ",
            16 + (n * 7 + w * 13) % 216
        ));
        width += word.chars().count() + 1;
        w += 1;
    }
    out.push_str("\r\n");
    out
}

/// `RssAnon` of this process, KiB.
fn rss_anon_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    status
        .lines()
        .find_map(|l| l.strip_prefix("RssAnon:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("RssAnon in /proc/self/status")
}

fn measure(hidden_for: Duration) {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    let feeds: Vec<Feed> = (0..TABS).map(|_| Feed::default()).collect();
    let shown = Rc::new(Cell::new(0));
    let views = Rc::new(RefCell::new(Vec::new()));
    let window = Driver::open_view(&mut cx, WINDOW, Rc::default(), |window, cx| {
        let made: Vec<Entity<TerminalView>> = feeds
            .iter()
            .map(|feed| {
                let feed = feed.clone();
                cx.new(|cx| {
                    TerminalView::new(
                        Box::new(feed),
                        Box::new(Capture::default()),
                        Keymap::defaults(),
                        window,
                        cx,
                    )
                    .expect("terminal view")
                })
            })
            .collect();
        *views.borrow_mut() = made.clone();
        cx.new(|_| Stack {
            views: made,
            shown: shown.clone(),
        })
    });
    let fixture = Fixture {
        id: "term-view".into(),
        available: "M1".into(),
        base: None,
        scene: "term-view".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, Rc::default());
    let views = views.take();
    let show = |driver: &mut Driver, i: usize| {
        shown.set(i);
        for (n, v) in views.iter().enumerate() {
            driver.cx.update(|cx| v.update(cx, |v, cx| v.set_visible(n == i, cx)));
        }
        driver.capture();
    };
    show(&mut driver, 0);
    let (cols, rows) = driver.cx.update(|cx| views[0].read(cx).grid());
    // Every mirror holds its history and a full screen before the baseline: the mirrors are not what is measured.
    let empty = rss_anon_kib();
    for (feed, view) in feeds.iter().zip(&views) {
        let text: String = (0..HISTORY + usize::from(rows))
            .map(|n| line(n, usize::from(cols)))
            .collect();
        feed.0
            .borrow_mut()
            .extend(text.into_bytes().chunks(64 * 1024).map(<[u8]>::to_vec));
        driver.cx.update(|cx| view.update(cx, |v, cx| v.pump(cx)));
        driver.cx.run_until_parked();
        assert!(feed.0.borrow().is_empty(), "the mirror parsed its history");
    }
    // Tab 0 paints its content: the window's glyph atlas holds every glyph the tabs show from here on.
    driver.capture();
    let before = rss_anon_kib();
    for i in 1..TABS {
        show(&mut driver, i);
        driver.advance(hidden_for);
    }
    show(&mut driver, 0);
    driver.advance(hidden_for);
    let after = rss_anon_kib();
    let paints: Vec<u64> = driver
        .cx
        .update(|cx| views.iter().map(|v| v.read(cx).paints()).collect());
    assert!(paints.iter().all(|p| *p >= 1), "every tab painted: {paints:?}");
    // Tabs 1… painted after the baseline and are hidden now; tab 0 is shown again.
    let hidden = TABS - 1;
    let kib = |from: u64, to: u64, n: usize| (to as f64 - from as f64) / n as f64;
    println!(
        "hidden-tab-memory: hidden {} s, {hidden} hidden tabs of {cols}×{rows} + {HISTORY} lines, backend {}: \
         RssAnon {before} → {after} KiB, {:.0} KiB per hidden tab (each mirror: {:.0} KiB)",
        hidden_for.as_secs(),
        backend.name(),
        kib(before, after, hidden),
        kib(empty, before, TABS),
    );
}

#[test]
#[ignore = "measurement (M5.T1): memory per hidden tab, hidden < 10 s"]
fn hidden_tab_memory_within_10_s() {
    measure(Duration::ZERO);
}

#[test]
#[ignore = "measurement (M5.T1): memory per hidden tab, hidden > 10 s"]
fn hidden_tab_memory_after_10_s() {
    measure(Duration::from_secs(11));
}
