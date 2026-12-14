//! `zk-emit`: the deterministic output generator of testing/E2E.md §2.9.
//!
//! ```text
//! zk-emit --lines N | --split-corpus | --ansi-mix SIZE [--seed S] | --text ESCAPED   [--hold-at OFFSET --release PIPE]
//! ```
//!
//! Each chunk is one write + flush. With `--hold-at`, output stops after exactly `OFFSET` bytes; the program then
//! opens `PIPE` for reading (that open is how the test sees the hold point) and goes on once a byte or EOF arrives.

use std::io::{Read, Write};

use zookeepr_testkit::emit::{Step, ansi_mix, lines, plan, split_stream};
use zookeepr_testkit::script::unescape;

fn fail(msg: &str) -> ! {
    eprintln!("zk-emit: {msg}");
    eprintln!(
        "usage: zk-emit --lines N | --split-corpus | --ansi-mix SIZE [--seed S] | --text ESCAPED [--hold-at OFFSET --release PIPE]"
    );
    std::process::exit(2);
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
    let mut chunks = chunks.unwrap_or_else(|| fail("no output mode"));
    if let Some(size) = mix {
        chunks = ansi_mix(size, seed).chunks(4096).map(<[u8]>::to_vec).collect();
    }
    if hold_at.is_some() != release.is_some() {
        fail("--hold-at and --release go together");
    }
    let mut out = std::io::stdout().lock();
    for step in plan(chunks, hold_at) {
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
