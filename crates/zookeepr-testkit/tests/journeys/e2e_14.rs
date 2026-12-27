//! E2E-14 · A flood through a visible tab (M2.X4): `zk-emit --ansi-mix` (10 MB at `pr` scale, 100 MB nightly) in
//! the app's focused shell tab while the palette opens and closes, with a second, deliberately slow viewer on the
//! same terminal that never credits until the flood is over.
//!
//! Real clock on purpose (E2E.md §2.10). The keystroke bound (250 ms) is the CI-relaxed functional one; the fps
//! budget of AC-PERF-09 / AC-BUD-12 is recorded by `just perf`. The flood is `zk-emit` itself rather than `cat` of
//! a file, so the same bytes reach the PTY from `sh` and from PowerShell (whose `cat` is `Get-Content`).

use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{Hold, PATIENCE, Screen, TestApp, scale, wait_for, zk_journey};

use super::app_steps::{connected, new_shell_tab, shell_exe};

/// The CI-relaxed keystroke-to-state bound.
const KEY_BOUND: Duration = Duration::from_millis(250);
/// The daemon's overflow threshold (AC-PROTO-21).
const OVERFLOW: usize = 4 << 20;
/// The scrollback cap (AC-VT-22).
const HISTORY_CAP: u32 = 10_000;
const DONE: &str = "zk-flood-done";
/// `DONE` as typed: the quotes keep the command line itself from ending with it (`sh` and PowerShell both join).
const DONE_TYPED: &str = "zk-flood\"\"-done";

/// Whether a line of the app's screen ends with `text` (the flood's last line has no newline, so the marker may
/// follow it on the same line).
fn screen_ends_line(state: &serde_json::Value, text: &str) -> bool {
    state["screen"]
        .as_array()
        .is_some_and(|l| l.iter().any(|l| l.as_str().is_some_and(|l| l.ends_with(text))))
}

/// The last non-empty line of the app's screen, trailing blanks trimmed.
fn last_line(state: &serde_json::Value) -> String {
    state["screen"]
        .as_array()
        .and_then(|l| l.iter().rev().filter_map(|l| l.as_str()).find(|l| !l.trim().is_empty()))
        .unwrap_or_default()
        .trim_end()
        .to_owned()
}

/// Sends `chord` and returns how long from writing it to the app until the reply showing `predicate` arrived:
/// the app's latency, not this process's own work in between (its transcript writes).
fn reflected(app: &mut AppDriver, chord: &str, predicate: serde_json::Value) -> Duration {
    app.keys(chord);
    let sent = app.last_sent();
    app.wait_within(predicate, PATIENCE);
    app.last_received().saturating_duration_since(sent)
}

zk_journey! {
    id = "E2E-14", milestone = "M2", platforms = "linux,windows", tier = "fast",
    fn e2e_14_flood_visible_tab(j) {
        let inst = j.instance(|b| b);
        let bytes = scale().flood_bytes();
        let emit = shell_exe(&inst, "zk-emit");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        app.add_folder_project("proj");
        let a = new_shell_tab(&mut app);
        let mut slow = TestApp::connect_as(&inst, "cli");
        let s = slow.attach(&a, 100, 30, false);
        slow.until_painted(s);
        slow.mirror_mut(s).crediting = false;

        let latencies = j.step(
            "flood the visible tab; the palette opens and closes within 250 ms of each keystroke",
            &["AC-PERF-09", "AC-BUD-12", "AC-PROTO-22"],
            || {
                app.type_text(&format!("{emit} --ansi-mix {bytes} --seed 7; echo {DONE_TYPED}\n"));
                let open = zookeepr_testkit::app_driver::chord_for("palette.open");
                let mut latencies = Vec::new();
                let deadline = Instant::now() + PATIENCE * 3;
                loop {
                    latencies.push(reflected(&mut app, &open, json!({"path": "$.palette", "exists": true})));
                    latencies.push(reflected(&mut app, "escape", json!({"path": "$.palette", "exists": false})));
                    if screen_ends_line(&app.query(), DONE) {
                        break;
                    }
                    assert!(Instant::now() < deadline, "the flood did not end");
                }
                let worst = latencies.iter().max().copied().unwrap_or_default();
                assert!(worst <= KEY_BOUND, "a keystroke took {worst:?} to show: {latencies:?}");
                latencies
            },
        );
        eprintln!("E2E-14: {} palette keystrokes during {bytes} bytes, worst {:?}", latencies.len(), latencies.iter().max());

        j.step(
            "the slow viewer: live DATA ≤ 64 KiB, a recovery paint with no history once it fell behind",
            &["AC-PROTO-05", "AC-PROTO-21", "AC-VT-27", "AC-PROTO-22"],
            || {
                slow.mirror_mut(s).crediting = true;
                if !cfg!(windows) {
                    slow.until("a recovery paint", |a| a.mirror(s).paints.iter().any(|p| p.recovery));
                }
                // Everything the daemon sent while the viewer did not credit is applied now.
                slow.drain_for(Duration::from_millis(50));
                let mirror = slow.mirror(s);
                match mirror.paints.iter().find(|p| p.recovery) {
                    Some(recovery) => assert_eq!(recovery.history_lines, 0, "{recovery:?}"),
                    // ConPTY renders the flood as screen updates, which may stay under the threshold; then the
                    // daemon must not have dropped anything.
                    None => assert!(
                        cfg!(windows) && mirror.peak_uncredited <= OVERFLOW,
                        "{} bytes behind a non-crediting viewer and no recovery paint",
                        mirror.peak_uncredited
                    ),
                }
                assert!(mirror.peak_uncredited <= OVERFLOW + (64 << 10), "peak {}", mirror.peak_uncredited);
                // `Mirror::apply` refuses any live DATA chunk over 64 KiB, so reaching here proves AC-PROTO-05.
                // The recovery paint carries no history: the screen itself must agree once the stream is drained.
                let deadline = Instant::now() + PATIENCE;
                loop {
                    let read = slow.read(&a, 30);
                    let daemon = Screen::from_read(&read);
                    if slow.mirror(s).screen(30) == daemon || Instant::now() >= deadline {
                        slow.mirror(s).assert_matches(&read);
                        break;
                    }
                    slow.drain_for(Duration::from_millis(20));
                }
            },
        );

        j.step(
            "after the flood: a fresh attach equals the daemon's screen, the scrollback is capped",
            &["AC-PROTO-17", "AC-VT-22"],
            || {
                let mut fresh = TestApp::connect_as(&inst, "cli");
                let f = fresh.attach(&a, 100, 30, false);
                fresh.until_painted(f);
                let begin = fresh.mirror(f).paints[0];
                assert!(begin.history_lines <= HISTORY_CAP, "history {}", begin.history_lines);
                let read = fresh.read(&a, 2000);
                fresh.mirror(f).assert_matches(&read);
                let state = app.query();
                assert!(screen_ends_line(&state, DONE), "{state:#}");
                assert_eq!(state["active_tab"], a.as_str(), "{state:#}");
            },
        );

        j.step("Ctrl+C during a second run stops it promptly", &["AC-PERF-09"], || {
            let mut hold = Hold::new(&inst);
            // Windows: the interrupted run is cmd.exe's (DECISIONS 2026-12-18): pwsh can crash when Ctrl+C meets
            // the end of the program it interrupts (PowerShell/PowerShell#28299), and the step tests the terminal's
            // interrupt path, not pwsh. cmd.exe echoes `""` as typed, so its markers hide behind `^` instead.
            let (run, marker, after) = if cfg!(windows) {
                app.type_text("cmd\n");
                wait_for("cmd.exe's prompt", PATIENCE, || {
                    let last = last_line(&app.query());
                    (last.ends_with('>') && !last.starts_with("PS ")).then_some(())
                });
                let exe = inst.helper("zk-emit");
                (format!("\"{}\"", exe.display()), "zk-flood^-done", "echo zk-after^-int\n")
            } else {
                (emit.clone(), DONE_TYPED, "echo zk-after\"\"-int\n")
            };
            // The marker follows `&&`: it shows only when `zk-emit` itself ran to its end. After `;` it would show
            // whenever the shell goes on with its line.
            app.type_text(&format!(
                "{run} --ansi-mix {bytes} --seed 7 --hold-at {} --release {} && echo {marker}-2\n",
                bytes / 2,
                hold.arg()
            ));
            hold.wait_reached();
            let start = Instant::now();
            app.keys("ctrl-c");
            // The shell may discard what is typed while it returns to its prompt: type once a prompt ends the
            // screen.
            let deadline = Instant::now() + PATIENCE;
            loop {
                let state = app.query();
                if ['>', '$', '%', '#'].iter().any(|p| last_line(&state).ends_with(*p)) {
                    break;
                }
                assert!(Instant::now() < deadline, "no prompt after Ctrl+C: {state:#}");
                std::thread::sleep(zookeepr_testkit::POLL);
            }
            app.type_text(after);
            let deadline = Instant::now() + PATIENCE;
            while !screen_ends_line(&app.query(), "zk-after-int") {
                assert!(Instant::now() < deadline, "no output after Ctrl+C: {:#}", app.query());
                std::thread::sleep(zookeepr_testkit::POLL);
            }
            let took = start.elapsed();
            assert!(took < Duration::from_secs(5), "Ctrl+C took {took:?}");
            let state = app.query();
            let lines = state["screen"].as_array().expect("screen");
            assert!(
                !lines.iter().any(|l| l.as_str().is_some_and(|l| l.ends_with(&format!("{DONE}-2")))),
                "the interrupted run went on: {state:#}"
            );
            drop(hold);
            wait_for("the prompt is back", PATIENCE, || {
                let read = slow.read(&a, 5);
                read["text"].as_str().is_some_and(|t| t.contains("zk-after-int")).then_some(())
            });
        });
        drop(slow);
        drop(app);
        inst.assert_sentinels_untouched();
    }
}
