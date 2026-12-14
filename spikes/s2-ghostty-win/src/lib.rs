//! The S2 runtime check shared by both spike exes: the S1 parse test (red `hi`) and the `OSC 7501;?` probe/reply,
//! through `zookeepr-vt` (and so `ghostty-vt-sys` in its Windows link mode).

use std::sync::{Arc, Mutex};
use zookeepr_vt::{Color, Hooks, Terminal};

/// The 80-byte reply recorded in S1 (`crates/zookeepr-vt/tests/fixtures/osc7501_probe_reply.bin`).
const PROBE_REPLY: &[u8] = include_bytes!("../../../crates/zookeepr-vt/tests/fixtures/osc7501_probe_reply.bin");

/// Runs both checks; returns the report lines and whether everything passed.
pub fn run(exe: &str) -> (String, bool) {
    let mut out = String::new();
    let mut ok = true;

    let mut t = Terminal::new(80, 24, Hooks::new()).expect("ghostty_terminal_new");
    t.write(b"\x1b[31mhi");
    let (h, i, e) = (t.cell(0, 0).unwrap(), t.cell(1, 0).unwrap(), t.cell(2, 0).unwrap());
    let parse =
        h.text == "h" && h.fg == Color::Palette(1) && i.text == "i" && i.fg == Color::Palette(1) && e.text.is_empty();
    ok &= parse;
    out += &format!(
        "{exe}: parse_red_cell {} (h={:?}/{:?} i={:?}/{:?} empty={:?})\n",
        verdict(parse),
        h.text,
        h.fg,
        i.text,
        i.fg,
        e.text
    );

    let replies = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let sink = replies.clone();
    let statuses = Arc::new(Mutex::new(0u32));
    let count = statuses.clone();
    let hooks = Hooks::new()
        .on_write_pty(move |b| sink.lock().unwrap().push(b.to_vec()))
        .on_program_status(move |_| *count.lock().unwrap() += 1);
    let mut t = Terminal::new(80, 24, hooks).expect("ghostty_terminal_new");
    t.write(b"\x1b]7501;?\x1b\\");
    let replies = replies.lock().unwrap().clone();
    let statuses = *statuses.lock().unwrap();
    let probe = replies.len() == 1 && replies[0] == PROBE_REPLY && statuses == 0;
    ok &= probe;
    out += &format!(
        "{exe}: osc7501_probe {} (replies={} bytes={} status_callbacks={statuses} reply={:?})\n",
        verdict(probe),
        replies.len(),
        replies.first().map_or(0, Vec::len),
        replies
            .first()
            .map(|r| String::from_utf8_lossy(r).into_owned())
            .unwrap_or_default()
    );
    (out, ok)
}

fn verdict(ok: bool) -> &'static str {
    if ok { "PASS" } else { "FAIL" }
}

/// Prints the report, appends it to `$S2_OUT` when set (the GUI-subsystem exe has no console), and exits 0/1.
pub fn main_for(exe: &str) -> ! {
    let (report, ok) = run(exe);
    print!("{report}");
    if let Ok(path) = std::env::var("S2_OUT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("open S2_OUT");
        f.write_all(report.as_bytes()).expect("write S2_OUT");
    }
    std::process::exit(if ok { 0 } else { 1 })
}
