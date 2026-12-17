//! Steps of the keyboard-layout journey (E2E-34): the app launched as if typed on a German keyboard
//! (`ZOOKEEPR_TEST_KEYBOARD_LAYOUT=de`, `AppDriver::press`), and a program in the visible shell that reports the
//! first key it reads, so a chord is seen reaching the PTY (or not) as the byte or key code the program got.

use serde_json::Value;
use zookeepr_testkit::app_driver::{AppDriver, keyboard_layout};
use zookeepr_testkit::{Instance, Must};

use crate::git_steps::until;

/// The app of `inst` on a German keyboard.
#[track_caller]
pub fn launch_german(inst: &Instance) -> AppDriver {
    AppDriver::launch_env(inst, &[], &[keyboard_layout("de")])
}

/// The visible tab's screen lines of `state`.
fn screen(state: &Value) -> Vec<String> {
    state["screen"]
        .as_array()
        .map(|lines| lines.iter().filter_map(|l| l.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// The screen of tab `id` (its mirror's text) in `state`.
pub fn tab_screen(state: &Value, id: &str) -> Value {
    state["tabs"]
        .as_array()
        .and_then(|tabs| tabs.iter().find(|t| t["id"] == id))
        .map_or(Value::Null, |t| t["screen"].clone())
}

/// Types the line `echo "<before><altgr keys><after>"` into the visible shell and returns once the typed line
/// has run: the AltGr keys (`press` names) between `before` and `after` are pressed on the German keyboard, the
/// rest is typed. Waits for `want` on the screen, which the typed line does not contain.
#[track_caller]
pub fn altgr_line(app: &mut AppDriver, before: &str, altgr: &str, after: &str, want: &str) {
    app.type_text(&format!("echo \"{before}"));
    app.press(altgr);
    app.type_text(&format!("{after}\"\n"));
    until(app, &format!("{want:?} on the visible tab"), |state| {
        screen(state).iter().any(|l| l.contains(want)).then_some(())
    });
}

/// Arms a one-key reader in the visible shell: a program that puts the terminal in raw mode, prints `ready` and
/// reads one key, then prints `zk<n>:<code>` (`code`: the byte read on Linux, the .NET `ConsoleKey` on Windows).
/// Returns once it waits. The shell's own echo of the key is off while it runs.
#[track_caller]
pub fn arm_reader(app: &mut AppDriver, n: u32) {
    let line = if cfg!(windows) {
        format!(
            "(\"zkre\" + \"ady{n}\"); $k = [Console]::ReadKey($true); \"zk{n}:$([int]$k.Key)\"\n"
        )
    } else {
        format!(
            "stty -icanon -echo min 1 time 0; echo zkre\"\"ady{n}; \
             k=$(dd bs=1 count=1 2>/dev/null | od -An -tu1 | tr -d ' '); stty sane; echo zk{n}:$k\n"
        )
    };
    app.type_text(&line);
    // Keys sent before the program runs can be dropped by the shell's own input handling: wait for it.
    let ready = format!("zkready{n}");
    until(app, &format!("the reader {n} waits"), |state| {
        screen(state).iter().any(|l| l.trim() == ready).then_some(())
    });
}

/// What the reader armed as `n` read: waits for its `zk<n>:<code>` line and returns the code.
#[track_caller]
pub fn reader_got(app: &mut AppDriver, n: u32) -> u32 {
    let prefix = format!("zk{n}:");
    until(app, &format!("the reader {n}'s report"), |state| {
        screen(state).iter().find_map(|l| {
            let code = l.trim().strip_prefix(&prefix)?;
            // The typed line holds `$k` / `$([int]$k.Key)`, never digits.
            code.parse::<u32>().ok()
        })
    })
}

/// The code the reader reports for the plain key `x` (a US keyboard's and a German one's alike).
pub const X: u32 = if cfg!(windows) { 88 } else { 120 };

/// The code the reader reports for `Ctrl+/` (what `Ctrl+Shift+7` arrives as on a German keyboard): the control
/// byte `0x1f` on Linux, `ConsoleKey.Oem2` on Windows.
pub const CTRL_SLASH: u32 = if cfg!(windows) { 191 } else { 31 };

/// The terminal zoom step the app shows.
pub fn terminal_zoom(state: &Value) -> i64 {
    state["zoom"]["terminal"].as_i64().must("the zoom step")
}

/// The ids of `state`'s tabs.
pub fn tab_ids(state: &Value) -> Vec<String> {
    state["tabs"]
        .as_array()
        .map(|tabs| {
            tabs.iter()
                .filter_map(|t| t["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Presses `chord` (`AppDriver::press` syntax) and waits until it has opened a tab: the active tab is a new one,
/// attached under its terminal id, its first screen row drawn and its input no longer held. Returns its id.
#[track_caller]
pub fn press_opens_tab(app: &mut AppDriver, chord: &str) -> String {
    let before = tab_ids(&app.query());
    app.press(chord);
    until(app, &format!("{chord} opens a live tab"), |state| {
        let active = state["active_tab"].as_str()?;
        (!before.iter().any(|t| t == active)
            && !active.starts_with("pending:")
            && state["input_held"] == false
            && !state["screen"][0].is_null())
        .then(|| active.to_owned())
    })
}
