//! What the app sends to a server before the protocol starts, and what it makes of the answers
//! (`docs/spikes/f-ssh.md` section 1). Pure; `ssh_deploy.rs` moves the bytes.
//!
//! One `ssh` runs `assets/ssh-connect.sh`: it answers `ready` or `missing`, takes the program in the second case, and
//! becomes the bridge. Where zookeepr never was it answers `new` first, and writes nothing before [`AGREED`]. The app sends nothing before the answer to the step before, so nothing on the server can read
//! ahead into what is meant for the next step.

use std::time::Duration;

use zookeepr_proto::release::Version;

use super::deploy::Bundle;
use super::server::End;
use super::ssh_end::Stage;
use super::status::sanitize_msg;

/// The script (`assets/ssh-connect.sh`); [`script`] puts its settings in front.
pub const SCRIPT: &str = include_str!("../../assets/ssh-connect.sh");

/// What the script waits for after [`Answer::New`].
pub const AGREED: &[u8] = b"yes\n";

/// How long nothing may happen before a connection is given up.
const QUIET: Duration = Duration::from_secs(45);
/// The same once the whole program was handed to `ssh`: the last megabytes are still under way, unseen, on a slow line.
/// One that is dead ends by `ServerAliveInterval`.
const CHECKING: Duration = Duration::from_secs(300);

/// What a login shell may print before the script's first answer.
pub const NOISE_MAX: usize = 64 << 10;
/// How much of that is kept for the message when no answer comes.
const NOISE_KEPT: usize = 2 << 10;

/// How long nothing may happen at `stage`. With `asking`, signing in waits for a person; the server has a limit of its
/// own for that.
pub fn patience(stage: Stage, asking: bool) -> Option<Duration> {
    match stage {
        Stage::Connecting if asking => None,
        // The user reads the question.
        Stage::Asking => None,
        Stage::Connecting | Stage::Installing | Stage::Starting => Some(QUIET),
        Stage::Checking => Some(CHECKING),
        Stage::Connected => None,
    }
}

/// `version` as one number that orders zookeepr's releases as [`Version`] does: a server's `sh` compares numbers, not
/// versions. Pre-releases of another name than alpha, beta and rc come before all of those.
pub fn rank(version: &Version) -> u64 {
    let (kind, number) = match version.pre() {
        None => (4, 0),
        Some(pre) => {
            let (name, number) = pre.split_once('.').unwrap_or((pre, "0"));
            let kind = match name {
                "alpha" => 1,
                "beta" => 2,
                "rc" => 3,
                _ => 0,
            };
            (kind, number.parse().unwrap_or(0))
        }
    };
    let [major, minor, patch] = version.numbers().map(u64::from);
    [minor, patch, kind, number]
        .into_iter()
        .fold(major.min(999), |rank, part| rank * 1000 + part.min(999))
}

/// The settings of one run of the script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run<'a> {
    /// Random letters and digits: what marks the script's answers.
    pub id: &'a str,
    /// Relative to the home there ([`super::deploy::root`]).
    pub root: &'a str,
    pub bundle: &'a Bundle,
    /// POSIX `cksum` of the same bytes ([`Cksum`]).
    pub crc: u32,
    pub rank: u64,
    pub isolated: bool,
    /// [`super::deploy::FORWARDED_FLAGS`] that are on.
    pub flags: &'a [&'a str],
}

/// What goes to the server first: the script with its settings in front.
pub fn script(run: &Run<'_>) -> String {
    let flags: Vec<String> = run.flags.iter().map(|flag| format!("{flag}=1")).collect();
    let settings: [(&str, &str); 9] = [
        ("id", run.id),
        ("root", run.root),
        ("key", &run.bundle.key),
        ("rank", &run.rank.to_string()),
        ("bytes", &run.bundle.len.to_string()),
        ("sha256", &run.bundle.sha256),
        ("crc", &run.crc.to_string()),
        ("isolated", if run.isolated { "1" } else { "0" }),
        ("flags", &flags.join(" ")),
    ];
    let mut text = String::with_capacity(SCRIPT.len() + 512);
    for (name, value) in settings {
        // All of them are letters, digits and `-+._/= `, so quotes are enough.
        text.push_str(&format!("{name}='{value}'\n"));
    }
    text.push_str(SCRIPT);
    text
}

/// The command `ssh` gives the login shell: `/bin/sh` reads `script` from the connection and runs it when it arrived
/// whole. A login script there may read a part of the input, and what is left of a script could do anything. One line
/// without anything a shell of another family (fish, csh) reads differently; in a list of processes it goes by its last
/// word.
pub fn command(script: &str) -> String {
    let len = script.len();
    let mut sum = Cksum::default();
    sum.update(script.as_bytes());
    let crc = sum.finish(len as u64);
    // `$(…)` drops the last line breaks, so a dot stands behind them.
    format!(
        r#"exec /bin/sh -c 't=$(head -c {len}; echo .); test "$(printf %s "${{t%.}}" | cksum)" = "{crc} {len}" || {{ echo "{NOT_WHOLE}" >&2; exit 1; }}; eval "${{t%.}}"' zookeepr-connect"#
    )
}

/// What the server says when the script did not arrive as it was sent.
pub(super) const NOT_WHOLE: &str =
    "The script of zookeepr did not arrive whole. A login script there may read standard input.";

/// An answer of the script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The program is there and becomes the bridge now.
    Ready { key: String, root: String },
    /// The login has administrator rights on Windows; another answer follows.
    Administrator,
    /// The script takes the program.
    Missing,
    /// The program that was sent is in place, and becomes the bridge now.
    Installed { key: String, root: String },
    /// Another number of bytes, or others, arrived.
    Damaged { bytes: String },
    /// Programs under this folder do not run.
    CannotRun { root: String },
    /// `Linux aarch64`.
    Unsupported(String),
    /// zookeepr is not set up there: the script waits for [`AGREED`].
    New,
    /// Nothing this build knows.
    Unknown(String),
}

/// Reads the server's stdout byte by byte until an answer, and no byte further: the next may be the protocol's.
#[derive(Debug)]
pub struct Listener {
    /// `<id> `.
    mark: String,
    line: Vec<u8>,
    skipped: usize,
    printed: Vec<u8>,
}

impl Listener {
    pub fn new(id: &str) -> Listener {
        Listener {
            mark: format!("{id} "),
            line: Vec::new(),
            skipped: 0,
            printed: Vec::new(),
        }
    }

    /// The next byte: an answer once its line is complete.
    pub fn byte(&mut self, byte: u8) -> Option<Answer> {
        if byte != b'\n' {
            self.line.push(byte);
            return None;
        }
        let answer = std::str::from_utf8(&self.line)
            .ok()
            .and_then(|line| line.trim_end_matches('\r').strip_prefix(&self.mark))
            .map(answer);
        if answer.is_none() {
            self.skipped += self.line.len() + 1;
            let room = NOISE_KEPT.saturating_sub(self.printed.len());
            self.line.push(byte);
            self.printed.extend(self.line.iter().take(room));
        }
        self.line.clear();
        answer
    }

    /// Whether more came than a login shell prints: this is no server that runs the script.
    pub fn flooded(&self) -> bool {
        self.skipped + self.line.len() > NOISE_MAX
    }

    /// What came instead of an answer.
    pub fn printed(&self) -> String {
        let rest = &self.line[..self.line.len().min(NOISE_KEPT)];
        String::from_utf8_lossy(&[self.printed.as_slice(), rest].concat()).into_owned()
    }
}

/// Whether `path` is a whole one, on Linux (`/…`) or on Windows (`C:\…`).
fn is_full_path(path: &str) -> bool {
    path.starts_with('/') || matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
}

fn answer(line: &str) -> Answer {
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let place = || {
        let (key, root) = rest.split_once(' ')?;
        is_full_path(root).then(|| (key.to_owned(), root.to_owned()))
    };
    match (word, place()) {
        ("ready", Some((key, root))) => Answer::Ready { key, root },
        ("installed", Some((key, root))) => Answer::Installed { key, root },
        ("administrator", _) => Answer::Administrator,
        ("missing", _) => Answer::Missing,
        ("new", _) => Answer::New,
        ("damaged", _) => Answer::Damaged { bytes: rest.to_owned() },
        ("cannot-run", _) => Answer::CannotRun { root: rest.to_owned() },
        ("unsupported", _) => Answer::Unsupported(sanitize_msg(rest)),
        _ => Answer::Unknown(line.to_owned()),
    }
}

/// What follows an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Ask whether zookeepr may be put there.
    Ask,
    /// Send the program.
    Send,
    /// The next bytes are the protocol's; `key` is the program that runs.
    Bridge {
        key: String,
        root: String,
    },
    End(End),
}

/// The step after `answer`; `sent`: the program was sent already. `bytes` is its length.
pub fn next(sent: bool, answer: Answer, bytes: u64) -> Step {
    let failed = |why: String| Step::End(End::NotInstalled(sanitize_msg(&why)));
    match answer {
        Answer::Ready { key, root } if !sent => Step::Bridge { key, root },
        Answer::Installed { key, root } if sent => Step::Bridge { key, root },
        Answer::Missing if !sent => Step::Send,
        Answer::Unsupported(system) => Step::End(End::Unsupported(system)),
        Answer::New if !sent => Step::Ask,
        Answer::Damaged { bytes: got } => failed(format!("The copy arrived damaged ({got} of {bytes} bytes).")),
        Answer::CannotRun { root } if root.starts_with('/') => {
            failed(format!("The server runs no programs from {root}."))
        }
        // zookeepr is not signed: Smart App Control lets nothing run that it does not know.
        Answer::CannotRun { .. } => {
            failed("Windows does not let zookeepr run. Smart App Control does that, or a company's rule.".into())
        }
        other => failed(format!("Unexpected answer: {other:?}")),
    }
}

/// How much of `total` is sent, in percent.
pub fn percent(sent: u64, total: u64) -> u8 {
    let part = sent.min(total).saturating_mul(100).checked_div(total).unwrap_or(100);
    u8::try_from(part).unwrap_or(100)
}

/// POSIX `cksum`, for a server without `sha256sum`: every system has that one. It finds a damaged copy; that nobody
/// changed the copy on its way is the connection's job.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cksum(u32);

const CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc >> 31 == 1 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

impl Cksum {
    pub fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 << 8) ^ CRC[((self.0 >> 24) as u8 ^ byte) as usize];
        }
    }

    /// The sum of the `len` bytes seen.
    pub fn finish(mut self, mut len: u64) -> u32 {
        while len > 0 {
            self.update(&[(len & 0xff) as u8]);
            len >>= 8;
        }
        !self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).expect("a version")
    }

    #[test]
    fn a_rank_orders_versions_as_versions_are_ordered() {
        let mut releases: Vec<Version> = [
            "0.1.0",
            "0.1.0-alpha.6",
            "0.1.0-alpha.10",
            "0.1.0-beta.1",
            "0.1.0-rc.1",
            "0.1.0-dev",
            "0.1.1-alpha.1",
            "0.2.0",
            "1.0.0-alpha",
            "1.0.0",
            "0.10.3",
        ]
        .map(version)
        .to_vec();
        releases.sort();
        // Semver puts names in the order of the alphabet; `dev` is the one that differs, and no release has it.
        releases.retain(|v| v.pre() != Some("dev"));
        let ranks: Vec<u64> = releases.iter().map(rank).collect();
        assert!(ranks.windows(2).all(|w| w[0] < w[1]), "{ranks:?}");
        assert!(rank(&version("0.1.0-dev")) < rank(&version("0.1.0-alpha.1")));
        // Written on servers: it never changes.
        assert_eq!(rank(&version("0.1.0-alpha.6")), 1_000_001_006);
        assert_eq!(rank(&version("2.0.5000")), 2_000_999_004_000);
    }

    #[test]
    fn the_command_reads_exactly_the_script() {
        let bundle = Bundle {
            len: 11,
            sha256: "ab".repeat(32),
            key: "0.1.0-af6482d3".into(),
            build: "0.1.0+af6482d3".into(),
        };
        let run = Run {
            id: "n1",
            root: ".zookeepr-home/01234567",
            bundle: &bundle,
            crc: 7,
            rank: 9,
            isolated: true,
            flags: &["ZOOKEEPR_ALLOW_REAL_HOME", "ZOOKEEPR_ALLOW_NETWORK"],
        };
        let text = script(&run);
        let expected = format!(
            "id='n1'\nroot='.zookeepr-home/01234567'\nkey='0.1.0-af6482d3'\nrank='9'\nbytes='11'\nsha256='{}'\n\
             crc='7'\nisolated='1'\nflags='ZOOKEEPR_ALLOW_REAL_HOME=1 ZOOKEEPR_ALLOW_NETWORK=1'\n",
            "ab".repeat(32)
        );
        assert_eq!(text.strip_suffix(SCRIPT), Some(expected.as_str()));
        let command = command(&text);
        assert!(command.contains(&format!("head -c {};", text.len())), "{command}");
        assert_eq!(command.matches('\'').count(), 2, "one word for every login shell");
        assert!(!command.contains(['\n', '!', '\\']), "{command}");
        assert!(!SCRIPT.contains('\r'));
    }

    /// Feeds `bytes`: the answers, and how many bytes each took.
    fn answers(listener: &mut Listener, bytes: &[u8]) -> Vec<(usize, Answer)> {
        let heard = |(i, &b)| listener.byte(b).map(|answer| (i + 1, answer));
        bytes.iter().enumerate().filter_map(heard).collect()
    }

    #[test]
    fn what_a_login_shell_prints_is_skipped() {
        let mut listener = Listener::new("n1");
        let noise = b"Welcome! n1 ready k /r\n\xff\0no newline";
        let line = b"\nn1 ready 0.1.0-af6482d3 /home/a b/r\r\n";
        let got = answers(&mut listener, &[noise.as_slice(), line, b"\x01\x02"].concat());
        let ready = Answer::Ready {
            key: "0.1.0-af6482d3".into(),
            root: "/home/a b/r".into(),
        };
        assert_eq!(got, [(noise.len() + line.len(), ready)]);
        assert!(!listener.flooded());
    }

    #[test]
    fn a_server_that_never_answers_is_told_by_its_first_lines_and_its_length() {
        let mut listener = Listener::new("n1");
        answers(&mut listener, b"This service allows sftp connections only.\n");
        answers(&mut listener, b"bye");
        assert_eq!(listener.printed(), "This service allows sftp connections only.\nbye");
        answers(&mut listener, &vec![b'x'; NOISE_MAX - 46]);
        assert!(!listener.flooded());
        answers(&mut listener, b"x");
        assert!(listener.flooded());
        assert!(listener.printed().len() <= 2 * NOISE_KEPT);
        let mut lines = Listener::new("n1");
        answers(&mut lines, &vec![b'\n'; NOISE_MAX]);
        assert!(!lines.flooded());
        answers(&mut lines, b"\n");
        assert!(lines.flooded() && lines.printed().len() == NOISE_KEPT);
    }

    #[test]
    fn answers_are_read_with_their_place() {
        let place = |rest: &str| answer(&format!("installed {rest}"));
        assert_eq!(
            place("k /r"),
            Answer::Installed {
                key: "k".into(),
                root: "/r".into()
            }
        );
        assert_eq!(
            place("k C:\\Users\\Zoë M\\AppData\\Local\\zookeepr"),
            Answer::Installed {
                key: "k".into(),
                root: "C:\\Users\\Zoë M\\AppData\\Local\\zookeepr".into()
            }
        );
        for bad in ["", "k", "k relative", "k C:", "k C:x", "k 1:\\x", "k \\x"] {
            assert!(matches!(place(bad), Answer::Unknown(_)), "{bad:?}");
        }
        assert_eq!(answer("administrator"), Answer::Administrator);
        assert_eq!(answer("missing"), Answer::Missing);
        assert_eq!(answer("new"), Answer::New);
        assert_eq!(answer("damaged 3"), Answer::Damaged { bytes: "3".into() });
        assert_eq!(answer("cannot-run /a b"), Answer::CannotRun { root: "/a b".into() });
        assert_eq!(
            answer("unsupported Linux\t aarch64"),
            Answer::Unsupported("Linux  aarch64".into())
        );
    }

    #[test]
    fn the_program_is_sent_once_and_only_when_asked_for() {
        let place = || ("k".to_owned(), "/r".to_owned());
        let ready = || {
            let (key, root) = place();
            Answer::Ready { key, root }
        };
        let installed = || {
            let (key, root) = place();
            Answer::Installed { key, root }
        };
        let (key, root) = place();
        let bridge = Step::Bridge { key, root };
        assert_eq!(next(false, ready(), 5), bridge);
        assert_eq!(next(false, Answer::Missing, 5), Step::Send);
        assert_eq!(next(true, installed(), 5), bridge);
        assert_eq!(next(false, Answer::New, 5), Step::Ask);
        // Out of order: the server does not run our script.
        for (sent, answer) in [
            (true, ready()),
            (true, Answer::Missing),
            (false, installed()),
            (true, Answer::New),
            (false, Answer::Unknown("x".into())),
        ] {
            assert!(
                matches!(next(sent, answer.clone(), 5), Step::End(End::NotInstalled(_))),
                "{sent} {answer:?}"
            );
        }
    }

    #[test]
    fn a_failed_installation_says_what_the_server_found() {
        let end = |answer| match next(true, answer, 5) {
            Step::End(End::NotInstalled(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            end(Answer::Damaged { bytes: "3".into() }),
            "The copy arrived damaged (3 of 5 bytes)."
        );
        assert_eq!(
            end(Answer::CannotRun { root: "/h/r".into() }),
            "The server runs no programs from /h/r."
        );
        // Seen on Windows 11 with Smart App Control on (2026-12-27).
        assert_eq!(
            end(Answer::CannotRun {
                root: r"C:\Users\zoë\AppData\Local\zookeepr".into()
            }),
            "Windows does not let zookeepr run. Smart App Control does that, or a company's rule."
        );
        assert_eq!(
            next(false, Answer::Unsupported("Linux aarch64".into()), 5),
            Step::End(End::Unsupported("Linux aarch64".into()))
        );
    }

    #[test]
    fn percents() {
        assert_eq!([percent(0, 300), percent(299, 300), percent(300, 300)], [0, 99, 100]);
        assert_eq!([percent(400, 300), percent(0, 0)], [100, 100]);
    }

    #[test]
    fn cksum_is_the_one_of_posix() {
        let sum = |bytes: &[u8]| {
            let mut sum = Cksum::default();
            let (a, b) = bytes.split_at(bytes.len() / 2);
            sum.update(a);
            sum.update(b);
            sum.finish(bytes.len() as u64)
        };
        // `printf … | cksum`.
        assert_eq!(sum(b""), 4_294_967_295);
        assert_eq!(sum(b"123456789"), 930_766_865);
        assert_eq!(sum(&b"zookeepr".repeat(100)), 536_876_479);
    }

    /// AC-SSH-24: a write that went through starts the wait anew. The last bytes are out of sight in the pipes and windows of
    /// `ssh` (up to 4 MiB), which a line of 128 kbit/s empties in time.
    #[test]
    fn only_a_person_is_waited_for_without_an_end() {
        assert_eq!(patience(Stage::Connecting, true), None);
        for stage in [Stage::Connecting, Stage::Installing, Stage::Checking, Stage::Starting] {
            assert!(patience(stage, false).is_some(), "{stage:?}");
            assert!(
                stage == Stage::Connecting || patience(stage, true).is_some(),
                "{stage:?}"
            );
        }
        assert_eq!(patience(Stage::Connected, false), None);
        assert_eq!(patience(Stage::Installing, true), Some(Duration::from_secs(45)));
        let unseen = Duration::from_secs((4 << 20) / (128_000 / 8));
        assert!(patience(Stage::Checking, false) > Some(unseen));
    }
}
