//! The fake harness's script language (`.zkfake`) and launch plan (`<h>/fake/plan.toml`), testing/E2E.md §2.4.
//! Pure: parsing, OSC encoding and plan selection; `zk-fake-harness` performs the commands.

use toml::{Table, Value};

/// `ESC ] <code> ; <body> ESC \`.
pub fn osc(code: &str, body: &str) -> Vec<u8> {
    format!("\x1b]{code};{body}\x1b\\").into_bytes()
}

/// Standard base64 with padding (OSC 7501 `msg`/`title` values).
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let mut word = [0u8; 4];
        word[1..=chunk.len()].copy_from_slice(chunk);
        let n = u32::from_be_bytes(word);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ABC[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The body of `emit 7577 <uuid>` from the recorded registration `fixture`: `{uuid}` and `{uuid64}` (its base64),
/// `{pid}` and `{time}` filled in, then `{mac}` as the SHA-256 of the body before `:mac=`, `:` and `token` (the
/// pane's `OSC7577_TOKEN`). A fixture with `{mac}` and no token gives `None`: like Codex, the fake does not report.
pub fn registration(fixture: &str, uuid: &str, pid: u32, time: u64, token: Option<&str>) -> Option<String> {
    use sha2::{Digest, Sha256};
    let body = fixture
        .trim_end()
        .replace("{uuid64}", &base64(uuid.as_bytes()))
        .replace("{uuid}", uuid)
        .replace("{pid}", &pid.to_string())
        .replace("{time}", &time.to_string());
    let Some((signed, _)) = body.split_once(":mac={mac}") else {
        return Some(body);
    };
    let digest = Sha256::new()
        .chain_update(signed)
        .chain_update(b":")
        .chain_update(token?)
        .finalize();
    let mac: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    Some(body.replace("{mac}", &mac))
}

/// The OSC 7501 report for `key=value` pairs; `msg` and `title` values are base64-encoded per the spec.
pub fn status_report(pairs: &[(String, String)]) -> Vec<u8> {
    let body: Vec<String> = pairs
        .iter()
        .map(|(k, v)| match k.as_str() {
            "msg" | "title" => format!("{k}={}", base64(v.as_bytes())),
            _ => format!("{k}={v}"),
        })
        .collect();
    osc("7501", &body.join(":"))
}

/// Decodes `\e`, `\n`, `\r`, `\t`, `\\` and `\xHH` escapes.
pub fn unescape(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match bytes.next() {
            Some(b'e') => out.push(0x1b),
            Some(b'n') => out.push(b'\n'),
            Some(b'r') => out.push(b'\r'),
            Some(b't') => out.push(b'\t'),
            Some(b'\\') => out.push(b'\\'),
            Some(b'x') => {
                let hex: Vec<u8> = bytes.by_ref().take(2).collect();
                let value = std::str::from_utf8(&hex)
                    .ok()
                    .filter(|h| h.len() == 2)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                    .ok_or_else(|| format!("bad \\x escape in {s:?}"))?;
                out.push(value);
            }
            other => return Err(format!("unknown escape \\{} in {s:?}", other.map_or('?', char::from))),
        }
    }
    Ok(out)
}

/// Splits on whitespace; `"…"` groups words (with `\"` and `\\` inside).
pub fn words(line: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut word = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            chars.next();
            if c != '"' {
                word.push(c);
                continue;
            }
            loop {
                match chars.next() {
                    None => return Err(format!("unterminated quote in {line:?}")),
                    Some('"') => break,
                    Some('\\') if matches!(chars.peek(), Some('"' | '\\')) => word.extend(chars.next()),
                    Some(c) => word.push(c),
                }
            }
        }
        out.push(word);
    }
    Ok(out)
}

/// One `.zkfake` command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// Bytes to write as they are (every `emit` form).
    Emit(Vec<u8>),
    /// `emit 7577 <uuid>`: the recorded registration fixture with the UUID filled in.
    Emit7577(String),
    Print(String),
    Lines(u64),
    Flood {
        bytes: usize,
        seed: u64,
    },
    Probe,
    SessionCreate,
    SessionRequire,
    /// `session hook [<id>] [<source>]`: creates the session `<id>` (else this launch's), then runs the session hook
    /// zookeepr installed for this harness the way the harness does (`SessionStart` with `source`, default
    /// `startup`; omp and Pi: what the extension runs).
    SessionHook {
        id: Option<String>,
        source: Option<String>,
    },
    WaitCtl(Option<String>),
    WaitInput(Vec<u8>),
    /// `composer <file> <app>`: plays the recorded composer in `<h>/fake/<file>` ([`crate::composer`]), reporting its
    /// turns as `<app>`.
    Composer {
        file: String,
        app: String,
    },
    WaitSignal(String),
    Cli(Vec<String>),
    /// Runs the `--settings` statusline command of this launch with the text on its stdin, as Claude Code does.
    Statusline(String),
    SpawnChild {
        setsid: bool,
        ignore_hup: bool,
        args: Vec<String>,
    },
    Exit(i32),
    /// `<harness> --version` reports this from now on: what an updater does.
    Version(String),
    KillSelf(String),
}

fn num<T: std::str::FromStr>(word: Option<&String>, what: &str) -> Result<T, String> {
    word.and_then(|w| w.parse().ok())
        .ok_or_else(|| format!("{what} needs a number"))
}

fn one(rest: &[String], what: &str) -> Result<String, String> {
    match rest {
        [word] => Ok(word.clone()),
        _ => Err(format!("{what} takes exactly one argument")),
    }
}

fn emit(rest: &[String]) -> Result<Cmd, String> {
    let (kind, args) = rest.split_first().ok_or("emit needs a kind")?;
    let joined = args.join(" ");
    let bytes = match kind.as_str() {
        "7501" => {
            let pairs = args
                .iter()
                .map(|a| {
                    a.split_once('=')
                        .map(|(k, v)| (k.to_owned(), v.to_owned()))
                        .ok_or_else(|| format!("emit 7501: {a:?} is not key=value"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if !pairs.iter().any(|(k, _)| k == "state") {
                return Err("emit 7501 needs state=".to_owned());
            }
            status_report(&pairs)
        }
        "7577" => return one(args, "emit 7577").map(Cmd::Emit7577),
        "133" => {
            let mark = one(args, "emit 133")?;
            if !matches!(mark.split(';').next(), Some("A" | "B" | "C" | "D")) {
                return Err(format!("emit 133: {mark:?} is not A|B|C|D[;code]"));
            }
            osc("133", &mark)
        }
        "7" => osc("7", &format!("file://localhost{}", one(args, "emit 7")?)),
        "2" => osc("2", &joined),
        "9" => osc("9", &joined),
        "raw" => unescape(&joined)?,
        other => return Err(format!("unknown emit kind {other:?}")),
    };
    Ok(Cmd::Emit(bytes))
}

/// One script line; `None` for a blank line or a `#` comment.
pub fn parse_line(line: &str) -> Result<Option<Cmd>, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Ok(None);
    }
    let words = words(trimmed)?;
    let (head, rest) = words.split_first().ok_or("empty command")?;
    let cmd = match (head.as_str(), rest.first().map(String::as_str)) {
        ("emit", _) => emit(rest)?,
        ("print", _) => Cmd::Print(rest.join(" ")),
        ("lines", _) => Cmd::Lines(num(rest.first(), "lines")?),
        ("flood", _) => Cmd::Flood {
            bytes: num(rest.first(), "flood bytes")?,
            seed: num(rest.get(1), "flood seed")?,
        },
        ("probe", None) => Cmd::Probe,
        ("session", Some("create")) => Cmd::SessionCreate,
        ("session", Some("require")) => Cmd::SessionRequire,
        ("session", Some("hook")) => Cmd::SessionHook {
            id: rest.get(1).cloned(),
            source: rest.get(2).cloned(),
        },
        ("wait", Some("ctl")) => Cmd::WaitCtl(rest.get(1).cloned()),
        ("wait", Some("input")) => Cmd::WaitInput(unescape(&rest[1..].join(" "))?),
        ("composer", Some(file)) => Cmd::Composer {
            file: file.to_owned(),
            app: one(&rest[1..], "composer <file>")?,
        },
        ("wait", Some("signal")) => Cmd::WaitSignal(one(&rest[1..], "wait signal")?),
        ("cli", Some(_)) => Cmd::Cli(rest.to_vec()),
        ("statusline", _) => Cmd::Statusline(one(rest, "statusline")?),
        ("spawn-child", _) => {
            let (mut setsid, mut ignore_hup, mut args) = (false, false, Vec::new());
            for word in rest {
                match word.as_str() {
                    "--setsid" if args.is_empty() => setsid = true,
                    "--ignore-hup" if args.is_empty() => ignore_hup = true,
                    _ => args.push(word.clone()),
                }
            }
            if args.is_empty() {
                return Err("spawn-child needs a program".to_owned());
            }
            Cmd::SpawnChild {
                setsid,
                ignore_hup,
                args,
            }
        }
        ("exit", _) => Cmd::Exit(num(rest.first(), "exit")?),
        ("version", _) => Cmd::Version(one(rest, "version")?),
        ("kill-self", _) => Cmd::KillSelf(one(rest, "kill-self")?),
        _ => return Err(format!("unknown command {trimmed:?}")),
    };
    Ok(Some(cmd))
}

/// A whole script; errors name the line.
pub fn parse_script(text: &str) -> Result<Vec<Cmd>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        match parse_line(line) {
            Ok(Some(cmd)) => out.push(cmd),
            Ok(None) => {}
            Err(err) => return Err(format!("line {}: {err}", n + 1)),
        }
    }
    Ok(out)
}

/// `*` matches any run of characters, `?` one.
pub fn glob(pattern: &str, s: &str) -> bool {
    fn matches(p: &[char], s: &[char]) -> bool {
        match p.split_first() {
            None => s.is_empty(),
            Some(('*', rest)) => (0..=s.len()).any(|skip| matches(rest, &s[skip..])),
            Some((&c, rest)) => s
                .split_first()
                .is_some_and(|(&x, tail)| (c == '?' || c == x) && matches(rest, tail)),
        }
    }
    let (p, s): (Vec<char>, Vec<char>) = (pattern.chars().collect(), s.chars().collect());
    matches(&p, &s)
}

/// Element-wise [`glob`]s; a `**` element matches the rest (zero or more elements).
pub fn argv_matches(patterns: &[String], argv: &[String]) -> bool {
    match patterns.split_first() {
        None => argv.is_empty(),
        Some((p, _)) if p == "**" => true,
        Some((p, rest)) => argv
            .split_first()
            .is_some_and(|(a, tail)| glob(p, a) && argv_matches(rest, tail)),
    }
}

/// One `[[launch]]` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub harness: String,
    pub argv: Vec<String>,
    pub script: String,
    /// How many launches it serves; unlimited when absent.
    pub times: Option<u32>,
}

/// `<h>/fake/plan.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub launches: Vec<Launch>,
    pub default_script: Option<String>,
    /// `[<harness>]` `help_lists_no_daemon`: what `<harness> --help` prints.
    pub no_daemon_help: Vec<String>,
    /// `[<harness>]` `version`: what `<harness> --version` reports (default: the minimum version).
    pub versions: Vec<(String, String)>,
}

fn string(table: &Table, key: &str) -> Result<Option<String>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(format!("{key} must be a string, not {other}")),
    }
}

/// Parses the plan.
pub fn parse_plan(text: &str) -> Result<Plan, String> {
    let table: Table = text.parse().map_err(|err| format!("plan.toml: {err}"))?;
    let mut plan = Plan::default();
    for (key, value) in &table {
        match (key.as_str(), value) {
            ("launch", Value::Array(entries)) => {
                for entry in entries {
                    let Value::Table(t) = entry else {
                        return Err("[[launch]] entries must be tables".to_owned());
                    };
                    let argv = match t.get("argv") {
                        None => vec!["**".to_owned()],
                        Some(Value::Array(items)) => items
                            .iter()
                            .map(|v| v.as_str().map(str::to_owned).ok_or("argv must be strings"))
                            .collect::<Result<_, _>>()?,
                        Some(_) => return Err("argv must be an array".to_owned()),
                    };
                    let times = match t.get("times") {
                        None => None,
                        Some(Value::Integer(n)) => Some(u32::try_from(*n).map_err(|_| "times out of range")?),
                        Some(_) => return Err("times must be an integer".to_owned()),
                    };
                    plan.launches.push(Launch {
                        harness: string(t, "harness")?.ok_or("[[launch]] needs harness")?,
                        argv,
                        script: string(t, "script")?.ok_or("[[launch]] needs script")?,
                        times,
                    });
                }
            }
            ("default", Value::Table(t)) => plan.default_script = string(t, "script")?,
            (harness, Value::Table(t)) => {
                if t.get("help_lists_no_daemon").and_then(Value::as_bool) == Some(true) {
                    plan.no_daemon_help.push(harness.to_owned());
                }
                if let Some(version) = string(t, "version")? {
                    plan.versions.push((harness.to_owned(), version));
                }
            }
            (other, _) => return Err(format!("unknown plan key {other:?}")),
        }
    }
    Ok(plan)
}

impl Plan {
    /// The `--version` the plan sets for `harness`.
    pub fn version(&self, harness: &str) -> Option<&str> {
        self.versions
            .iter()
            .find(|(h, _)| h == harness)
            .map(|(_, v)| v.as_str())
    }

    /// The script for a launch: the first matching `[[launch]]` with uses left (`used[i]` launches served so far),
    /// else the default. Returns the entry index (to count the use) and the script.
    pub fn select(&self, harness: &str, argv: &[String], used: &[u32]) -> Option<(Option<usize>, String)> {
        // Scripts name the arguments the user's launch has, not zookeepr's statusline injection (M4.Q11).
        let stripped;
        let argv = if harness == "claude" {
            stripped = crate::fake_harness::without_statusline(argv.to_vec());
            &stripped[..]
        } else {
            argv
        };
        self.launches
            .iter()
            .enumerate()
            .find(|(i, l)| {
                l.harness == harness
                    && l.times.is_none_or(|t| used.get(*i).copied().unwrap_or(0) < t)
                    && argv_matches(&l.argv, argv)
            })
            .map(|(i, l)| (Some(i), l.script.clone()))
            .or_else(|| self.default_script.clone().map(|s| (None, s)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn base64_reference_vectors() {
        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
            ("Build", "QnVpbGQ="),
            ("Compiling", "Q29tcGlsaW5n"),
        ];
        for (plain, coded) in cases {
            assert_eq!(base64(plain.as_bytes()), coded, "{plain}");
        }
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
        assert_eq!(base64(&[0, 0, 0]), "AAAA");
    }

    #[test]
    fn emit_7501_encodes_msg_and_title() {
        let cmd = parse_line("emit 7501 state=working id=build app=cargo title=Build msg=Compiling").unwrap();
        assert_eq!(
            cmd,
            Some(Cmd::Emit(
                b"\x1b]7501;state=working:id=build:app=cargo:title=QnVpbGQ=:msg=Q29tcGlsaW5n\x1b\\".to_vec()
            ))
        );
        assert_eq!(
            parse_line(r#"emit 7501 state=blocked msg="Allow edit?""#).unwrap(),
            Some(Cmd::Emit(osc(
                "7501",
                &format!("state=blocked:msg={}", base64(b"Allow edit?"))
            )))
        );
        assert!(parse_line("emit 7501 app=x").unwrap_err().contains("state="));
        assert!(parse_line("emit 7501 state").unwrap_err().contains("key=value"));
    }

    #[test]
    fn emit_other_kinds() {
        let emit = |l: &str| match parse_line(l).unwrap() {
            Some(Cmd::Emit(b)) => b,
            other => panic!("{other:?}"),
        };
        assert_eq!(emit("emit 133 A"), b"\x1b]133;A\x1b\\");
        assert_eq!(emit("emit 133 D;0"), b"\x1b]133;D;0\x1b\\");
        assert!(parse_line("emit 133 E").is_err());
        assert!(parse_line("emit 133").is_err());
        assert_eq!(emit("emit 7 /tmp/a"), b"\x1b]7;file://localhost/tmp/a\x1b\\");
        assert!(parse_line("emit 7 /a /b").is_err());
        assert_eq!(emit("emit 2 my title"), b"\x1b]2;my title\x1b\\");
        assert_eq!(emit("emit 9 hi there"), b"\x1b]9;hi there\x1b\\");
        assert_eq!(emit(r"emit raw \e[31mX\x41\n"), b"\x1b[31mXA\n");
        assert_eq!(
            parse_line("emit 7577 0b4c5c1e-1111-4222-8333-444455556666").unwrap(),
            Some(Cmd::Emit7577("0b4c5c1e-1111-4222-8333-444455556666".to_owned()))
        );
        assert!(parse_line("emit 7577").is_err());
        // The recorded form, signed with the pane's token (the protocol's published `clear` example).
        let clear = "pid={pid}:time={time}:clear=1:mac={mac}";
        assert_eq!(
            registration(clear, "u", 74877, 1_795_543_200, Some("dummy-token-replace-me")).as_deref(),
            Some(
                "pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93"
            )
        );
        assert_eq!(registration(clear, "u", 1, 2, None), None);
        assert_eq!(
            registration("argv={uuid64}:id={uuid}\n", "ab", 1, 2, None).as_deref(),
            Some("argv=YWI=:id=ab")
        );
        assert!(parse_line("emit 52 x").unwrap_err().contains("unknown emit kind"));
        assert!(parse_line("emit").is_err());
    }

    #[test]
    fn other_commands() {
        let p = |l: &str| parse_line(l).unwrap().unwrap();
        assert_eq!(p("print hello  world"), Cmd::Print("hello world".to_owned()));
        assert_eq!(p("lines 5000"), Cmd::Lines(5000));
        assert_eq!(p("flood 1024 7"), Cmd::Flood { bytes: 1024, seed: 7 });
        assert_eq!(p("probe"), Cmd::Probe);
        assert_eq!(p("session create"), Cmd::SessionCreate);
        assert_eq!(p("session require"), Cmd::SessionRequire);
        assert_eq!(p("session hook"), Cmd::SessionHook { id: None, source: None });
        assert_eq!(
            p("session hook U clear"),
            Cmd::SessionHook {
                id: Some("U".into()),
                source: Some("clear".into())
            }
        );
        assert_eq!(p("wait ctl"), Cmd::WaitCtl(None));
        assert_eq!(p("wait ctl turn-1"), Cmd::WaitCtl(Some("turn-1".to_owned())));
        assert_eq!(p(r"wait input y\r"), Cmd::WaitInput(b"y\r".to_vec()));
        assert_eq!(p("wait signal TERM"), Cmd::WaitSignal("TERM".to_owned()));
        assert_eq!(p("cli worktree current"), Cmd::Cli(s(&["worktree", "current"])));
        assert_eq!(
            p(r#"statusline "{\"a\": 1}""#),
            Cmd::Statusline(r#"{"a": 1}"#.to_owned())
        );
        assert_eq!(
            p("spawn-child --setsid --ignore-hup zk-test-block /p --ignore-hup"),
            Cmd::SpawnChild {
                setsid: true,
                ignore_hup: true,
                args: s(&["zk-test-block", "/p", "--ignore-hup"])
            }
        );
        assert_eq!(
            p("spawn-child zk-test-block"),
            Cmd::SpawnChild {
                setsid: false,
                ignore_hup: false,
                args: s(&["zk-test-block"])
            }
        );
        assert!(parse_line("spawn-child --setsid").is_err());
        // Flags after the program are the program's.
        assert_eq!(
            p("spawn-child prog --setsid"),
            Cmd::SpawnChild {
                setsid: false,
                ignore_hup: false,
                args: s(&["prog", "--setsid"])
            }
        );
        assert_eq!(p("exit 7"), Cmd::Exit(7));
        assert_eq!(p("exit -1"), Cmd::Exit(-1));
        assert_eq!(p("version 1.2.0"), Cmd::Version("1.2.0".to_owned()));
        assert_eq!(p("kill-self TERM"), Cmd::KillSelf("TERM".to_owned()));
        for bad in [
            "exit",
            "exit x",
            "lines",
            "flood 1",
            "wait",
            "wait signal",
            "cli",
            "session",
            "probe x",
            "nope",
        ] {
            assert!(parse_line(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_line("  # comment").unwrap(), None);
        assert_eq!(parse_line("   ").unwrap(), None);
    }

    #[test]
    fn script_errors_name_the_line() {
        let cmds = parse_script("# t\nprint a\n\nexit 0\n").unwrap();
        assert_eq!(cmds, vec![Cmd::Print("a".to_owned()), Cmd::Exit(0)]);
        assert_eq!(
            parse_script("print a\nbogus\n").unwrap_err(),
            "line 2: unknown command \"bogus\""
        );
    }

    #[test]
    fn words_and_quotes() {
        assert_eq!(words(" a  b\tc ").unwrap(), s(&["a", "b", "c"]));
        assert_eq!(words(r#"x "a b" c"#).unwrap(), s(&["x", "a b", "c"]));
        assert_eq!(
            words(r#"msg="say \"hi\" \\ ok""#).unwrap(),
            s(&[r#"msg=say "hi" \ ok"#])
        );
        assert_eq!(words(r#""a\nb""#).unwrap(), s(&[r"a\nb"]));
        assert_eq!(words("").unwrap(), Vec::<String>::new());
        assert!(words(r#"a "b"#).is_err());
    }

    #[test]
    fn unescape_forms() {
        assert_eq!(unescape(r"a\e\n\r\t\\\x7f").unwrap(), b"a\x1b\n\r\t\\\x7f");
        assert!(unescape(r"\q").is_err());
        assert!(unescape(r"\x4").is_err());
        assert!(unescape(r"\xzz").is_err());
        assert!(unescape("\\").is_err());
    }

    #[test]
    fn glob_and_argv() {
        assert!(glob("*", ""));
        assert!(glob("a*c", "abbbc"));
        assert!(glob("a?c", "abc"));
        assert!(!glob("a?c", "ac"));
        assert!(!glob("abc", "abd"));
        assert!(glob("*-id", "--session-id"));
        assert!(!glob("*x", "abc"));
        assert!(glob("a**", "a"));
        assert!(glob("*b*b", "abab"));
        assert!(!glob("", "a"));
        assert!(argv_matches(
            &s(&["--session-id", "*", "**"]),
            &s(&["--session-id", "U", "p"])
        ));
        assert!(argv_matches(
            &s(&["--session-id", "*", "**"]),
            &s(&["--session-id", "U"])
        ));
        assert!(!argv_matches(&s(&["--session-id", "*", "**"]), &s(&["--session-id"])));
        assert!(!argv_matches(&s(&["--resume", "*"]), &s(&["--resume", "U", "x"])));
        assert!(argv_matches(&s(&["--resume", "*"]), &s(&["--resume", "U"])));
        assert!(argv_matches(&[], &[]));
        assert!(!argv_matches(&[], &s(&["x"])));
        assert!(argv_matches(&s(&["**"]), &[]));
    }

    #[test]
    fn plan_selects_first_unconsumed_match_then_default() {
        let plan = parse_plan(
            r#"
[[launch]]
harness = "claude"
argv = ["--session-id", "*", "**"]
script = "turn.zkfake"
times = 1
[[launch]]
harness = "claude"
argv = ["--resume", "*"]
script = "resume.zkfake"
[codex]
help_lists_no_daemon = true
[pi]
help_lists_no_daemon = false
version = "0.9.0"
[default]
script = "idle.zkfake"
"#,
        )
        .unwrap();
        assert_eq!(plan.launches.len(), 2);
        assert_eq!(plan.launches[0].times, Some(1));
        assert_eq!(plan.launches[1].times, None);
        assert_eq!(plan.no_daemon_help, s(&["codex"]));
        assert_eq!((plan.version("pi"), plan.version("codex")), (Some("0.9.0"), None));
        let launch = s(&["--session-id", "U", "fix it"]);
        assert_eq!(
            plan.select("claude", &launch, &[]),
            Some((Some(0), "turn.zkfake".to_owned()))
        );
        assert_eq!(
            plan.select("claude", &launch, &[0]),
            Some((Some(0), "turn.zkfake".to_owned()))
        );
        assert_eq!(
            plan.select("claude", &launch, &[1]),
            Some((None, "idle.zkfake".to_owned()))
        );
        let resume = s(&["--resume", "U"]);
        assert_eq!(
            plan.select("claude", &resume, &[1, 99]),
            Some((Some(1), "resume.zkfake".to_owned()))
        );
        assert_eq!(plan.select("pi", &resume, &[]), Some((None, "idle.zkfake".to_owned())));
        assert_eq!(Plan::default().select("pi", &resume, &[]), None);
        // `argv` defaults to anything.
        let any = parse_plan("[[launch]]\nharness = \"pi\"\nscript = \"a\"\n").unwrap();
        assert_eq!(any.select("pi", &s(&["x", "y"]), &[]), Some((Some(0), "a".to_owned())));
    }

    #[test]
    fn plan_errors() {
        for bad in [
            "[[launch]]\nscript = \"a\"\n",
            "[[launch]]\nharness = \"a\"\n",
            "[[launch]]\nharness = 1\nscript = \"a\"\n",
            "[[launch]]\nharness = \"a\"\nscript = \"a\"\nargv = \"x\"\n",
            "[[launch]]\nharness = \"a\"\nscript = \"a\"\nargv = [1]\n",
            "[[launch]]\nharness = \"a\"\nscript = \"a\"\ntimes = -1\n",
            "[[launch]]\nharness = \"a\"\nscript = \"a\"\ntimes = \"1\"\n",
            "launch = [1]\n",
            "x = 1\n",
            "[pi]\nversion = 1\n",
            "not toml",
        ] {
            assert!(parse_plan(bad).is_err(), "{bad}");
        }
    }
}
