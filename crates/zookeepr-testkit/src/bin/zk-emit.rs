//! `zk-emit`: the deterministic output generator of testing/E2E.md §2.9.
//!
//! ```text
//! zk-emit --lines N | --split-corpus | --ansi-mix SIZE [--seed S] | --text ESCAPED   [--hold-at OFFSET --release PIPE]
//! zk-emit --screen FILE
//! ```
//!
//! Each chunk is one write + flush; `--ansi-mix` is made as it is written, 64 KiB per write. With `--hold-at`, output
//! stops after exactly `OFFSET` bytes; the program then opens `PIPE` for reading (that open is how the test sees the
//! hold point) and goes on once a byte or EOF arrives.
//!
//! `--screen` plays a full-screen program: it writes `FILE` (a screen that starts with its own clear) in one write,
//! writes it again after every resize of its terminal, and runs until it is killed (the UI harness's FakeCore tabs).

use std::io::{Read, Write};

use zookeepr_testkit::emit::{AnsiMix, Step, lines, plan, split_stream};
use zookeepr_testkit::script::unescape;

fn fail(msg: &str) -> ! {
    eprintln!("zk-emit: {msg}");
    eprintln!(
        "usage: zk-emit --lines N | --split-corpus | --ansi-mix SIZE [--seed S] | --text ESCAPED [--hold-at OFFSET --release PIPE]"
    );
    eprintln!("       zk-emit --screen FILE");
    std::process::exit(2);
}

/// `--screen FILE`: the screen now and after every resize, forever.
fn screen(path: Option<String>) -> ! {
    let path = path.unwrap_or_else(|| fail("--screen needs a file"));
    let bytes = std::fs::read(&path).unwrap_or_else(|err| fail(&format!("{path}: {err}")));
    // Listening before the first write: a resize while it is written still redraws.
    let mut resizes =
        zookeepr_testkit::resize::Resizes::new().unwrap_or_else(|err| fail(&format!("terminal resizes: {err}")));
    let mut out = std::io::stdout().lock();
    loop {
        if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
            std::process::exit(1);
        }
        if let Err(err) = resizes.wait() {
            fail(&format!("terminal resizes: {err}"));
        }
    }
}

fn number<T: std::str::FromStr>(value: Option<String>, flag: &str) -> T {
    value
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| fail(&format!("{flag} needs a number")))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut chunks: Option<Vec<Vec<u8>>> = None;
    let (mut mix, mut seed, mut hold_at, mut release) = (None, 0u64, None, None);
    while let Some(arg) = args.next() {
        let set = |chunks: &mut Option<Vec<Vec<u8>>>, value: Vec<Vec<u8>>| {
            if chunks.replace(value).is_some() {
                fail("give one output mode");
            }
        };
        match arg.as_str() {
            "--screen" => {
                let path = args.next();
                if chunks.is_some() || hold_at.is_some() || release.is_some() || args.next().is_some() {
                    fail("--screen takes no other option");
                }
                screen(path)
            }
            "--lines" => set(&mut chunks, vec![lines(number(args.next(), "--lines"))]),
            "--split-corpus" => set(&mut chunks, split_stream()),
            "--ansi-mix" => {
                mix = Some(number::<usize>(args.next(), "--ansi-mix"));
                set(&mut chunks, Vec::new());
            }
            "--seed" => seed = number(args.next(), "--seed"),
            "--text" => {
                let text = args.next().unwrap_or_else(|| fail("--text needs a value"));
                set(&mut chunks, vec![unescape(&text).unwrap_or_else(|err| fail(&err))]);
            }
            "--hold-at" => hold_at = Some(number::<usize>(args.next(), "--hold-at")),
            "--release" => release = Some(args.next().unwrap_or_else(|| fail("--release needs a path"))),
            other => fail(&format!("unknown argument {other:?}")),
        }
    }
    let chunks = chunks.unwrap_or_else(|| fail("no output mode"));
    if hold_at.is_some() != release.is_some() {
        fail("--hold-at and --release go together");
    }
    let writes: Box<dyn Iterator<Item = Vec<u8>>> = match mix {
        Some(size) => Box::new(AnsiMix::new(size, seed)),
        None => Box::new(chunks.into_iter()),
    };
    let mut out = std::io::stdout().lock();
    for step in plan(writes, hold_at) {
        match step {
            Step::Write(bytes) => {
                if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
                    std::process::exit(1);
                }
            }
            Step::Hold => {
                let path = release.as_deref().unwrap_or_default();
                let mut pipe = std::fs::File::open(path).unwrap_or_else(|err| fail(&format!("{path}: {err}")));
                let _ = pipe.read(&mut [0u8; 16]);
            }
        }
    }
}
