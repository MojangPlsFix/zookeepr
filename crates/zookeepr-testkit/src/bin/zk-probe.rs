//! `zk-probe`: the raw-mode terminal query probe (M0.S4 prototype, M1.X1; terminal-wsl.md §Shared test fixtures).
//!
//! ```text
//! zk-probe [--queries da1,dsr,cpr,osc7501,osc7501-bel,osc52] [--wait-input] [--print ESCAPED] [--deadline-ms 2000]
//!          [--out FILE]
//! ```
//!
//! It turns canonical mode and echo off; with `--wait-input` it prints [`READY`] on a line of its own and waits (up
//! to 60 s) for any input, which it discards, so a test can attach before the queries go out (input sent before the
//! terminal is raw may be lost: send it after `READY`). It writes `--print` (decoded like `zk-emit --text`), then runs
//! one round per query (`zookeepr_testkit::probe`): the query and a fence, read up to the fence's reply under the
//! deadline. It restores the terminal, prints one report line per query and `result=PASS|FAIL` to stdout, and
//! writes them to `--out` (whole, through a rename). Exit 0 = every query passed, 1 = one failed, 2 = error. The
//! default queries are `da1,dsr,cpr,osc7501`.

use std::time::{Duration, Instant};

use zookeepr_testkit::probe::{Query, Round, Term, query};
use zookeepr_testkit::script::unescape;

struct Args {
    queries: Vec<&'static Query>,
    print: Vec<u8>,
    wait_input: bool,
    deadline: Duration,
    out: Option<String>,
}

/// How long `--wait-input` waits.
const WAIT_INPUT: Duration = Duration::from_secs(60);

/// What `--wait-input` prints once the terminal is raw.
const READY: &str = "zk-probe-ready";

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        queries: Vec::new(),
        print: Vec::new(),
        wait_input: false,
        deadline: Duration::from_secs(2),
        out: None,
    };
    let mut names = "da1,dsr,cpr,osc7501".to_owned();
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--queries" => names = value()?,
            "--print" => args.print = unescape(&value()?)?,
            "--wait-input" => args.wait_input = true,
            "--deadline-ms" => {
                let ms = value()?.parse().map_err(|err| format!("--deadline-ms: {err}"))?;
                args.deadline = Duration::from_millis(ms);
            }
            "--out" => args.out = Some(value()?),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    args.queries = names
        .split(',')
        .map(|name| query(name).ok_or_else(|| format!("unknown query {name:?}")))
        .collect::<Result<_, _>>()?;
    Ok(args)
}

fn run(args: &Args) -> Result<Vec<Round>, String> {
    let mut term = Term::open()?;
    if args.wait_input {
        term.write(format!("{READY}\r\n").as_bytes())?;
        let deadline = Instant::now() + WAIT_INPUT;
        while term.read(deadline)?.is_empty() {
            if Instant::now() >= deadline {
                return Err("--wait-input: no input".to_owned());
            }
        }
    }
    if !args.print.is_empty() {
        term.write(&args.print)?;
    }
    let mut rounds = Vec::new();
    for q in &args.queries {
        let mut round = Round::new(q);
        term.write(&round.writes())?;
        let deadline = Instant::now() + args.deadline;
        while Instant::now() < deadline {
            let chunk = term.read(deadline)?;
            if round.feed(&chunk) {
                break;
            }
        }
        rounds.push(round);
    }
    Ok(rounds)
}

fn main() {
    let args = parse_args().unwrap_or_else(|err| {
        eprintln!("zk-probe: {err}");
        std::process::exit(2);
    });
    let rounds = run(&args).unwrap_or_else(|err| {
        eprintln!("zk-probe: {err}");
        std::process::exit(2);
    });
    let passed = rounds.iter().all(Round::passed);
    let mut text: String = rounds.iter().map(|r| r.report() + "\n").collect();
    text.push_str(if passed { "result=PASS\n" } else { "result=FAIL\n" });
    print!("{text}");
    if let Some(path) = &args.out {
        let tmp = format!("{path}.tmp");
        if let Err(err) = std::fs::write(&tmp, &text).and_then(|()| std::fs::rename(&tmp, path)) {
            eprintln!("zk-probe: write {path}: {err}");
            std::process::exit(2);
        }
    }
    std::process::exit(if passed { 0 } else { 1 });
}
