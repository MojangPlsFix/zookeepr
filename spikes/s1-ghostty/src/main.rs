//! M0.S1 spike: libghostty-vt 1.1.0 through hand-written FFI (see ffi.rs).
//!
//! `s1-ghostty check`                 parse/cell, OSC 7501 callback + probe reply, continuation export
//! `s1-ghostty gen <path> [bytes]`    write the deterministic mixed-ANSI fixture (default 100,000,000 bytes)
//! `s1-ghostty bench <path> [runs]`   parse the fixture into 130x48 with 10,000-line scrollback, best of `runs`

mod ffi;

use ffi::*;
use std::ffi::c_void;
use std::process::ExitCode;
use std::ptr;
use std::time::{Duration, Instant};

struct Term(GhosttyTerminal);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Color {
    Default,
    Palette(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cell {
    cp: u32,
    has_text: bool,
    fg: Color,
    bg: Color,
    flags: u16,
}

fn color(c: GhosttyStyleColor) -> Color {
    match c.tag {
        GHOSTTY_STYLE_COLOR_NONE => Color::Default,
        GHOSTTY_STYLE_COLOR_PALETTE => Color::Palette(unsafe { c.value.palette }),
        _ => {
            let rgb = unsafe { c.value.rgb };
            Color::Rgb(rgb.r, rgb.g, rgb.b)
        }
    }
}

fn ok(r: GhosttyResult, what: &str) -> Result<(), String> {
    if r == GHOSTTY_SUCCESS { Ok(()) } else { Err(format!("{what} returned {r}")) }
}

unsafe extern "C" fn collect(userdata: *mut c_void, data: *const u8, len: usize) -> bool {
    let out = unsafe { &mut *(userdata as *mut Vec<u8>) };
    out.extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
    true
}

impl Term {
    fn new(cols: u16, rows: u16) -> Term {
        let mut t = ptr::null_mut();
        let r = unsafe { ghostty_terminal_new(ptr::null(), &mut t, cols, rows) };
        assert!(r == GHOSTTY_SUCCESS && !t.is_null(), "ghostty_terminal_new returned {r}");
        Term(t)
    }

    fn set(&self, opt: GhosttyTerminalOption, value: *const c_void) -> Result<(), String> {
        ok(unsafe { ghostty_terminal_set(self.0, opt, value) }, &format!("ghostty_terminal_set({opt})"))
    }

    fn write(&self, bytes: &[u8]) {
        unsafe { ghostty_terminal_vt_write(self.0, bytes.as_ptr(), bytes.len()) }
    }

    fn cell(&self, x: u16, y: u32) -> Result<Cell, String> {
        let point = GhosttyPoint {
            tag: GHOSTTY_POINT_TAG_ACTIVE,
            value: GhosttyPointValue { coordinate: GhosttyPointCoordinate { x, y } },
        };
        let mut gref = GhosttyGridRef { node: ptr::null_mut(), x: 0, y: 0 };
        let mut cell: GhosttyCell = 0;
        let mut cp: u32 = 0;
        let mut has_text = false;
        let mut style = std::mem::MaybeUninit::<GhosttyStyle>::zeroed();
        unsafe {
            ok(ghostty_terminal_grid_ref(self.0, point, &mut gref), "ghostty_terminal_grid_ref")?;
            ok(ghostty_grid_ref_cell(&gref, &mut cell), "ghostty_grid_ref_cell")?;
            ok(ghostty_cell_get(cell, GHOSTTY_CELL_DATA_CODEPOINT, (&raw mut cp).cast()), "cell codepoint")?;
            ok(ghostty_cell_get(cell, GHOSTTY_CELL_DATA_HAS_TEXT, (&raw mut has_text).cast()), "cell has_text")?;
            ok(ghostty_grid_ref_style(&gref, style.as_mut_ptr()), "ghostty_grid_ref_style")?;
        }
        let style = unsafe { style.assume_init() };
        Ok(Cell { cp, has_text, fg: color(style.fg_color), bg: color(style.bg_color), flags: style.flags })
    }

    fn row(&self, y: u32, cols: u16) -> Result<Vec<Cell>, String> {
        (0..cols).map(|x| self.cell(x, y)).collect()
    }

    fn cursor(&self) -> Result<(u16, u16), String> {
        let (mut x, mut y) = (0u16, 0u16);
        unsafe {
            ok(ghostty_terminal_get(self.0, GHOSTTY_TERMINAL_DATA_CURSOR_X, (&raw mut x).cast()), "cursor x")?;
            ok(ghostty_terminal_get(self.0, GHOSTTY_TERMINAL_DATA_CURSOR_Y, (&raw mut y).cast()), "cursor y")?;
        }
        Ok((x, y))
    }

    fn ground(&self) -> Result<bool, String> {
        let mut g = false;
        ok(unsafe { ghostty_terminal_get(self.0, GHOSTTY_TERMINAL_DATA_VT_GROUND, (&raw mut g).cast()) }, "vt ground")?;
        Ok(g)
    }

    fn continuation(&self) -> Result<Vec<u8>, String> {
        let mut needed = 0usize;
        let r = unsafe { ghostty_terminal_continuation_buf(self.0, ptr::null_mut(), 0, &mut needed) };
        if r != GHOSTTY_SUCCESS && r != -3 {
            return Err(format!("ghostty_terminal_continuation_buf(size query) returned {r}"));
        }
        let mut buf = vec![0u8; needed];
        let mut written = 0usize;
        ok(
            unsafe { ghostty_terminal_continuation_buf(self.0, buf.as_mut_ptr(), buf.len(), &mut written) },
            "ghostty_terminal_continuation_buf",
        )?;
        buf.truncate(written);
        Ok(buf)
    }

    /// The screen as VT ("paint"), with every formatter extra (cursor, style, modes, ...).
    fn paint(&self) -> Result<Vec<u8>, String> {
        let mut f = ptr::null_mut();
        let emit = GHOSTTY_FORMATTER_FORMAT_VT;
        let extras = GHOSTTY_FORMATTER_EXTRAS_ALL;
        let trim = false;
        let mut out = Vec::new();
        unsafe {
            ok(ghostty_formatter_terminal_new(ptr::null(), &mut f, self.0), "ghostty_formatter_terminal_new")?;
            let r = (|| {
                ok(ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_EMIT, (&raw const emit).cast()), "formatter emit")?;
                ok(ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_EXTRAS, (&raw const extras).cast()), "extras")?;
                ok(ghostty_formatter_set(f, GHOSTTY_FORMATTER_OPT_TRIM, (&raw const trim).cast()), "formatter trim")?;
                let writer = GhosttyWriter { write: collect, userdata: (&raw mut out).cast() };
                ok(ghostty_formatter_format(f, writer), "ghostty_formatter_format")
            })();
            ghostty_formatter_free(f);
            r?;
        }
        Ok(out)
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        unsafe { ghostty_terminal_free(self.0) }
    }
}

// ---- checks ------------------------------------------------------------------------------------------------

fn check_red_cell() -> Result<String, String> {
    let t = Term::new(80, 24);
    t.write(b"\x1b[31mhi");
    let (h, i, empty) = (t.cell(0, 0)?, t.cell(1, 0)?, t.cell(2, 0)?);
    let want = |c: Cell, cp: char| c.cp == cp as u32 && c.has_text && c.fg == Color::Palette(1);
    if !want(h, 'h') || !want(i, 'i') {
        return Err(format!("(0,0)={h:?} (1,0)={i:?}"));
    }
    if empty.cp != 0 || empty.has_text || empty.fg != Color::Default {
        return Err(format!("(2,0) not empty/default: {empty:?}"));
    }
    Ok("(0,0)='h' (1,0)='i' fg=palette 1; (2,0) empty, default fg".into())
}

#[derive(Debug)]
struct Report {
    state: i32,
    kind: i32,
    progress: i8,
    id: Vec<u8>,
    app: Vec<u8>,
    title: Vec<u8>,
    message: Vec<u8>,
}

#[derive(Default)]
struct Hooks {
    pty: Vec<Vec<u8>>,
    reports: Vec<Report>,
}

unsafe extern "C" fn on_write_pty(_t: GhosttyTerminal, userdata: *mut c_void, data: *const u8, len: usize) {
    let hooks = unsafe { &mut *(userdata as *mut Hooks) };
    hooks.pty.push(unsafe { std::slice::from_raw_parts(data, len) }.to_vec());
}

unsafe extern "C" fn on_program_status(
    _t: GhosttyTerminal,
    userdata: *mut c_void,
    report: *const GhosttyTerminalProgramStatus,
) {
    let hooks = unsafe { &mut *(userdata as *mut Hooks) };
    let r = unsafe { &*report };
    hooks.reports.push(Report {
        state: r.state,
        kind: r.kind,
        progress: r.progress,
        id: r.id.bytes().to_vec(),
        app: r.app.bytes().to_vec(),
        title: r.title.bytes().to_vec(),
        message: r.message.bytes().to_vec(),
    });
}

const PROBE_REPLY: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

fn hooked_term(hooks: &mut Hooks, program_status: bool) -> Result<Term, String> {
    let t = Term::new(80, 24);
    let wp: GhosttyTerminalWritePtyFn = on_write_pty;
    let ps: GhosttyTerminalProgramStatusFn = on_program_status;
    t.set(GHOSTTY_TERMINAL_OPT_USERDATA, (hooks as *mut Hooks).cast())?;
    t.set(GHOSTTY_TERMINAL_OPT_WRITE_PTY, wp as *const c_void)?;
    if program_status {
        t.set(GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS, ps as *const c_void)?;
    }
    Ok(t)
}

fn check_program_status_callback() -> Result<String, String> {
    let mut hooks = Hooks::default();
    let t = hooked_term(&mut hooks, true)?;
    t.write(b"\x1b]7501;state=blocked:kind=permission:app=terraform:msg=QXBwbHk/\x1b\\");
    drop(t);
    let [r] = hooks.reports.as_slice() else {
        return Err(format!("{} callbacks, want 1", hooks.reports.len()));
    };
    let good = r.state == GHOSTTY_PROGRAM_STATUS_STATE_BLOCKED
        && r.kind == GHOSTTY_PROGRAM_STATUS_KIND_PERMISSION
        && r.progress == -1
        && r.id.is_empty()
        && r.app == b"terraform"
        && r.title.is_empty()
        && r.message == b"Apply?";
    if !good || !hooks.pty.is_empty() {
        return Err(format!("report {r:?}, pty writes {:?}", hooks.pty));
    }
    Ok("1 callback: state=blocked kind=permission progress=-1 app=terraform msg=\"Apply?\"".into())
}

fn check_probe_reply() -> Result<String, String> {
    let mut hooks = Hooks::default();
    let t = hooked_term(&mut hooks, true)?;
    t.write(b"\x1b]7501;?\x1b\\");
    let st_reply = std::mem::take(&mut hooks.pty);
    t.write(b"\x1b]7501;?\x07");
    let bel_reply = std::mem::take(&mut hooks.pty);
    drop(t);
    if st_reply.as_slice() != [PROBE_REPLY] {
        return Err(format!("ST probe replies {:?}", st_reply.iter().map(|r| esc(r)).collect::<Vec<_>>()));
    }
    if !hooks.reports.is_empty() {
        return Err(format!("probe fired {} program-status callbacks", hooks.reports.len()));
    }
    let mut hooks_off = Hooks::default();
    let t = hooked_term(&mut hooks_off, false)?;
    t.write(b"\x1b]7501;?\x1b\\");
    drop(t);
    if !hooks_off.pty.is_empty() {
        return Err("probe answered with PROGRAM_STATUS unset".into());
    }
    Ok(format!(
        "1 WRITE_PTY reply {}; BEL query -> {}; no reply without the callback",
        esc(PROBE_REPLY),
        bel_reply.iter().map(|r| esc(r)).collect::<Vec<_>>().join(" + ")
    ))
}

fn check_truncated_report() -> Result<String, String> {
    let mut hooks = Hooks::default();
    let t = hooked_term(&mut hooks, true)?;
    t.write(b"\x1b]7501;state=bl\x1b\\ok");
    let (o, k) = (t.cell(0, 0)?, t.cell(1, 0)?);
    drop(t);
    if !hooks.reports.is_empty() || o.cp != 'o' as u32 || k.cp != 'k' as u32 {
        return Err(format!("{} callbacks, (0,0)={o:?} (1,0)={k:?}", hooks.reports.len()));
    }
    Ok("no callback; following text 'ok' renders at (0,0)".into())
}

/// One read ends mid-sequence: the continuation is exactly `want`, and a fresh terminal fed
/// paint + continuation + the next read equals the original terminal.
fn check_split(first: &[u8], want: &[u8], rest: &[u8]) -> Result<String, String> {
    let a = Term::new(80, 24);
    let max: usize = 64;
    a.set(GHOSTTY_TERMINAL_OPT_CONTINUATION_MAX_BYTES, (&raw const max).cast())?;
    a.write(first);
    let cont = a.continuation()?;
    if cont != want || a.ground()? {
        return Err(format!("continuation {} (ground={}), want {}", esc(&cont), a.ground()?, esc(want)));
    }
    let paint = a.paint()?;
    a.write(rest);
    let b = Term::new(80, 24);
    b.write(&paint);
    b.write(&cont);
    b.write(rest);
    let (ra, rb) = (a.row(0, 80)?, b.row(0, 80)?);
    if ra != rb || a.cursor()? != b.cursor()? {
        let diff: Vec<_> = (0..80).filter(|&i| ra[i] != rb[i]).map(|i| (i, ra[i], rb[i])).take(4).collect();
        return Err(format!("replay differs: cursor {:?} vs {:?}, cells {diff:?}", a.cursor()?, b.cursor()?));
    }
    // The replayed row must carry what the split bytes produced, not just an untouched blank row.
    let last = ra.iter().rposition(|c| c.has_text).ok_or("row 0 empty")?;
    Ok(format!(
        "continuation {}; replay matches (last cell U+{:04X} fg {:?}, paint {} B)",
        esc(&cont),
        ra[last].cp,
        ra[last].fg,
        paint.len()
    ))
}

fn check_split_csi() -> Result<String, String> {
    check_split(b"ab\x1b[3", b"\x1b[3", b"1mX")
}

fn check_split_utf8() -> Result<String, String> {
    // U+1D11E MUSICAL SYMBOL G CLEF = F0 9D 84 9E
    check_split(b"a\x1b[32m\xF0\x9D", b"\xF0\x9D", b"\x84\x9E")
}

fn esc(bytes: &[u8]) -> String {
    bytes.escape_ascii().to_string()
}

fn run_checks() -> ExitCode {
    let checks: [(&str, fn() -> Result<String, String>); 6] = [
        ("parse_red_cell", check_red_cell),
        ("osc7501_callback", check_program_status_callback),
        ("osc7501_probe_reply", check_probe_reply),
        ("osc7501_truncated", check_truncated_report),
        ("continuation_split_csi", check_split_csi),
        ("continuation_split_utf8", check_split_utf8),
    ];
    let target = if cfg!(target_env = "musl") { "musl" } else { "glibc" };
    let mut failed = 0;
    for (name, f) in checks {
        match f() {
            Ok(detail) => println!("PASS {name} [{target}]: {detail}"),
            Err(e) => {
                failed += 1;
                println!("FAIL {name} [{target}]: {e}");
            }
        }
    }
    if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

// ---- throughput ----------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

const WORDS: &[&str] = &[
    "Compiling", "Finished", "Running", "warning:", "error[E0308]:", "test", "ok", "src/main.rs", "fn", "let",
    "mut", "->", "=>", "impl", "async", "await", "tokio", "serde", "zookeepr", "agent", "tool_call", "Read",
    "Edit", "Bash", "the", "a", "with", "for", "in", "of", "result", "Ok(())", "Vec<u8>", "&str", "0x7ffd",
    "12.4s", "PASS", "FAIL", "crates/zookeepr-vt/src/lib.rs:142:17", "expected", "found", "|", "^^^^",
];
const UTF8: &[&str] = &[
    "é", "ü", "ñ", "ø", "→", "✓", "✗", "•", "─", "│", "┌", "└", "日本語", "中文字符", "한국어", "🦀", "🚀",
    "✨", "…", "—", "°", "π", "λ", "Ω", "Привет", "Ελληνικά", "👍🏽", "⚠️",
];
const SGR: &[&str] = &[
    "0", "1", "2", "3", "4", "7", "22", "23", "24", "27", "31", "32", "33", "34", "35", "36", "90", "91", "92",
    "93", "1;31", "1;32", "38;5;208", "38;5;39", "48;5;236", "38;2;255;121;198", "38;2;80;250;123",
    "48;2;40;42;54", "39", "49",
];

fn push_words(out: &mut Vec<u8>, rng: &mut Rng, n: usize, utf8_every: usize) {
    for i in 0..n {
        if i > 0 {
            out.push(b' ');
        }
        let w = if utf8_every > 0 && rng.below(utf8_every) == 0 { rng.pick(UTF8) } else { rng.pick(WORDS) };
        out.extend_from_slice(w.as_bytes());
    }
}

fn push_sgr(out: &mut Vec<u8>, rng: &mut Rng) {
    out.extend_from_slice(b"\x1b[");
    out.extend_from_slice(rng.pick(SGR).as_bytes());
    out.push(b'm');
}

/// Deterministic agent/build-log style output: SGR (16, 256, truecolor), UTF-8 (accents, CJK, emoji,
/// box drawing), progress-bar redraws, cursor moves (CUP, CUU, CUF, save/restore), erases, tabs, long lines
/// that wrap at 130 columns, and the odd OSC title/hyperlink.
fn gen_fixture(len: usize) -> Vec<u8> {
    let mut rng = Rng(0x5EED_0000_0001);
    let mut out = Vec::with_capacity(len + 4096);
    while out.len() < len {
        let r = rng.below(100);
        match r {
            0..=34 => {
                if rng.below(3) == 0 {
                    out.extend_from_slice(b"\x1b[1;32m   Compiling\x1b[0m ");
                }
                let span = if rng.below(8) == 0 { 40 } else { 14 };
                let n = 3 + rng.below(span);
                push_words(&mut out, &mut rng, n, 0);
            }
            35..=52 => {
                for _ in 0..2 + rng.below(6) {
                    push_sgr(&mut out, &mut rng);
                    let n = 1 + rng.below(4);
                    push_words(&mut out, &mut rng, n, 6);
                    out.push(b' ');
                }
                out.extend_from_slice(b"\x1b[0m");
            }
            53..=67 => {
                let n = 4 + rng.below(16);
                push_words(&mut out, &mut rng, n, 2);
            }
            68..=77 => {
                for _ in 0..3 + rng.below(4) {
                    let pct = rng.below(101);
                    let filled = pct * 40 / 100;
                    out.extend_from_slice(b"\r\x1b[2K\x1b[36m[");
                    out.extend(std::iter::repeat_n(b'=', filled));
                    out.push(b'>');
                    out.extend(std::iter::repeat_n(b' ', 40 - filled));
                    out.extend_from_slice(format!("]\x1b[0m {pct:3}% ⠋ building").as_bytes());
                }
            }
            78..=87 => match rng.below(3) {
                0 => {
                    let (row, col) = (1 + rng.below(48), 1 + rng.below(120));
                    out.extend_from_slice(format!("\x1b7\x1b[{row};{col}H").as_bytes());
                    push_sgr(&mut out, &mut rng);
                    push_words(&mut out, &mut rng, 2, 3);
                    out.extend_from_slice(b"\x1b[0m\x1b8");
                }
                1 => {
                    out.extend_from_slice(b"\x1b[1A\x1b[2K");
                    push_words(&mut out, &mut rng, 5, 4);
                }
                _ => {
                    out.extend_from_slice(format!("\x1b[{}C", 1 + rng.below(20)).as_bytes());
                    push_words(&mut out, &mut rng, 4, 0);
                    out.extend_from_slice(b"\x1b[K");
                }
            },
            88..=94 => {
                let (sign, sgr) = if rng.below(2) == 0 { ("+", "\x1b[32m") } else { ("-", "\x1b[31m") };
                out.extend_from_slice(format!("{sgr}{sign} ").as_bytes());
                push_words(&mut out, &mut rng, 6, 5);
                out.extend_from_slice(b"\x1b[0m");
            }
            95..=98 => {
                for _ in 0..4 {
                    push_words(&mut out, &mut rng, 1, 3);
                    out.push(b'\t');
                }
            }
            _ => {
                if rng.below(2) == 0 {
                    out.extend_from_slice(b"\x1b]0;zookeepr: agent working\x07");
                } else {
                    out.extend_from_slice(b"\x1b]8;;https://example.com/build/42\x1b\\log\x1b]8;;\x1b\\");
                }
            }
        }
        out.extend_from_slice(b"\r\n");
    }
    out.truncate(len);
    out
}

fn bench(path: &str, runs: usize) -> ExitCode {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e} (run `s1-ghostty gen {path}`)"));
    const CHUNK: usize = 64 * 1024;
    let target = if cfg!(target_env = "musl") { "musl" } else { "glibc" };
    let mut times = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t = Term::new(130, 48);
        let lines: usize = 10_000;
        let bytes: usize = usize::MAX;
        t.set(GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES, (&raw const lines).cast()).unwrap();
        t.set(GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES, (&raw const bytes).cast()).unwrap();
        let start = Instant::now();
        for chunk in data.chunks(CHUNK) {
            t.write(chunk);
        }
        times.push(start.elapsed());
        drop(t);
    }
    times.sort();
    let mbps = |d: Duration| data.len() as f64 / 1e6 / d.as_secs_f64();
    let best = times[0];
    let median = times[times.len() / 2];
    println!(
        "bench [{target}] {} bytes, 130x48, 10000-line scrollback, {CHUNK}-byte writes, {runs} runs: \
         best {:.3}s = {:.1} MB/s, median {:.3}s = {:.1} MB/s",
        data.len(),
        best.as_secs_f64(),
        mbps(best),
        median.as_secs_f64(),
        mbps(median)
    );
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("check") | None => run_checks(),
        Some("gen") => {
            let path = args.get(2).expect("gen <path> [bytes]");
            let len = args.get(3).map_or(100_000_000, |s| s.parse().expect("bytes"));
            let data = gen_fixture(len);
            std::fs::write(path, &data).unwrap_or_else(|e| panic!("write {path}: {e}"));
            let esc_count = data.iter().filter(|&&b| b == 0x1b).count();
            let non_ascii = data.iter().filter(|&&b| b >= 0x80).count();
            println!("wrote {path}: {} bytes, {esc_count} ESC, {non_ascii} non-ASCII bytes", data.len());
            ExitCode::SUCCESS
        }
        Some("bench") => {
            let path = args.get(2).expect("bench <path> [runs]");
            let runs = args.get(3).map_or(5, |s| s.parse().expect("runs"));
            bench(path, runs)
        }
        Some(other) => {
            eprintln!("unknown command {other}; use check | gen <path> [bytes] | bench <path> [runs]");
            ExitCode::from(2)
        }
    }
}
