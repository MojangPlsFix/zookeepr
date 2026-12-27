//! IO shell of the app's update: the requests (the usage client's `ureq` and TLS setup, redirects allowed because
//! GitHub serves files from another host) and the downloaded files. The rules are in the parent module.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use ureq::tls::RootCerts;
use zookeepr_proto::release::{CheckFailure, Checked, MARK, Source, Version};

use super::{
    CHECK, FETCH, Limits, NOUN_OF_ALPHA_5, SUMS, answer, file_url, files, latest_of, latest_url, list_url, refusal,
    verify,
};
use crate::core::info::VERSION;
use crate::usage::http::user_agent;
use crate::usage::http_sys::tls;

/// One small answer: the release list, the checksums, the installer.
const SMALL: Limit = Limit {
    bytes: 4 << 20,
    time: Duration::from_secs(30),
};
/// The archive.
const LARGE: Limit = Limit {
    bytes: 512 << 20,
    time: Duration::from_secs(30 * 60),
};
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REDIRECTS: u32 = 5;

struct Limit {
    bytes: u64,
    time: Duration,
}

/// Why a request got no answer to use, and the detail for the log.
struct Unanswered {
    why: CheckFailure,
    detail: String,
}

impl Unanswered {
    fn new(why: CheckFailure, detail: String) -> Unanswered {
        Unanswered { why, detail }
    }
}

/// `zookeepr app-update check [<known>]` and `zookeepr app-update fetch <version> <dir>`; the exit code. An error is one line on
/// stderr, for a check with its [`CheckFailure`] on stdout.
pub fn run(args: &[String]) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        [CHECK] => told(check(None)),
        [CHECK, known] => told(check(Some(known))),
        [FETCH, version, dir] => fetch(version, Path::new(dir)),
        _ => {
            eprintln!("usage: zookeepr app-update check [<known>] | fetch <version> <dir>");
            return 2;
        }
    };
    match done {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

/// Whether `args` (without the program) are how an app of alpha 5 looks for a release or downloads one. `update check` is
/// the user's too since then: it is the app's when the app itself started it. Delete after alpha 7.
pub fn asked_by_alpha_5(args: &[OsString]) -> bool {
    let args: Vec<_> = args.iter().map(|arg| arg.to_str()).collect();
    match args[..] {
        [Some(noun), Some(FETCH), Some(_), Some(_)] => noun == NOUN_OF_ALPHA_5,
        [Some(noun), Some(CHECK)] => noun == NOUN_OF_ALPHA_5 && started_by_an_app(),
        _ => false,
    }
}

/// Whether the process that started this one is an app. Where `/proc` does not say it is none: on Windows nothing can take
/// the place of the program while the app runs.
fn started_by_an_app() -> bool {
    let parent = || {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        let pid = status.lines().find_map(|line| line.strip_prefix("PPid:"))?;
        fs::read_link(format!("/proc/{}/exe", pid.trim())).ok()
    };
    // An install beside it took its file away.
    parent().is_some_and(|exe| {
        let name = exe.file_name().unwrap_or_default().to_string_lossy();
        name.strip_suffix(" (deleted)").unwrap_or(&name) == "zookeepr-app"
    })
}

/// [`run`] as alpha 5 has it: the check prints the bare [`Answer`](zookeepr_proto::release::Answer). Delete after alpha 7.
pub fn run_for_alpha_5(args: &[String]) -> i32 {
    if args != [CHECK] {
        return run(args);
    }
    let answer = check(None)
        .map_err(|unanswered| unanswered.detail)
        .and_then(|checked| match checked {
            Checked::Listed(answer) => serde_json::to_string(&answer).map_err(|e| e.to_string()),
            Checked::Unchanged => Err("the release list was not read".to_owned()),
        });
    match answer {
        Ok(answer) => {
            println!("{answer}");
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

fn source() -> Result<Source, String> {
    Source::of(|key| std::env::var(key).ok()).ok_or_else(|| "this instance does not look for updates".to_owned())
}

/// Prints what a check brought.
fn told(checked: Result<Checked, Unanswered>) -> Result<(), String> {
    let print = |json: serde_json::Result<String>| json.map(|json| println!("{json}")).map_err(|e| e.to_string());
    match checked {
        Ok(checked) => print(serde_json::to_string(&checked)),
        Err(Unanswered { why, detail }) => {
            print(serde_json::to_string(&why))?;
            Err(detail)
        }
    }
}

/// Looks for a release. With `known`, the one the app knows already, the list is only read when the latest is another.
fn check(known: Option<&str>) -> Result<Checked, Unanswered> {
    let local = |detail| Unanswered::new(CheckFailure::Local, detail);
    let source = source().map_err(local)?;
    let running = Version::parse(VERSION).ok_or_else(|| local(format!("{VERSION} is no released version")))?;
    if let Some(known) = known {
        let known = Version::parse(known).ok_or_else(|| local(format!("{known:?} is no version")))?;
        if latest(&source)? == Some(known) {
            return Ok(Checked::Unchanged);
        }
    }
    let mut body = Vec::new();
    client(&source, &SMALL, REDIRECTS)
        .get(&list_url(&source), &SMALL)?
        .read_to_end(&mut body)
        .map_err(|e| Unanswered::new(CheckFailure::Unreachable, format!("cannot read the release list: {e}")))?;
    answer(&body, &running)
        .map(Checked::Listed)
        .map_err(|e| Unanswered::new(CheckFailure::Unusable, e))
}

/// The version of the latest release, from where its page redirects to.
fn latest(source: &Source) -> Result<Option<Version>, Unanswered> {
    let response = client(source, &SMALL, 0).ask(&latest_url(source))?;
    Ok(header(&response, "location").and_then(latest_of))
}

/// Downloads what an install of `version` needs into the new folder `dir`, marked as the updater's ([`MARK`]), and checks
/// it. On any error `dir` is gone again; one that exists already is somebody's and refused.
fn fetch(version: &str, dir: &Path) -> Result<(), String> {
    let source = source()?;
    let version = Version::parse(version).ok_or_else(|| format!("{version:?} is no version"))?;
    dir.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::create_dir(dir))
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let fetched = File::create(dir.join(MARK))
        .map_err(|e| format!("cannot write in {}: {e}", dir.display()))
        .and_then(|_| download(&source, &version, dir));
    if fetched.is_err() {
        let _ = discard(dir);
    }
    fetched
}

/// Removes what a failed [`fetch`] left, the mark last: a folder that keeps a file (one a scanner holds open) is still
/// known as the updater's, and the app clears it before the next one.
fn discard(dir: &Path) -> io::Result<()> {
    let mark = dir.join(MARK);
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path != mark {
            fs::remove_file(path)?;
        }
    }
    fs::remove_file(mark)?;
    fs::remove_dir(dir)
}

fn download(source: &Source, version: &Version, dir: &Path) -> Result<(), String> {
    save(source, version, SUMS, dir, &SMALL)?;
    let sums = fs::read_to_string(dir.join(SUMS)).map_err(|e| format!("cannot read {SUMS}: {e}"))?;
    let [installer, archive] = files(cfg!(windows), version);
    for (file, limit) in [(installer, &SMALL), (archive, &LARGE)] {
        let got = save(source, version, &file, dir, limit)?;
        verify(&sums, &file, &got)?;
    }
    Ok(())
}

/// Saves `file` of release `version` in `dir`; its SHA-256.
fn save(source: &Source, version: &Version, file: &str, dir: &Path, limit: &Limit) -> Result<String, String> {
    let mut from = client(source, limit, REDIRECTS)
        .get(&file_url(source, version, file), limit)
        .map_err(|e| e.detail)?;
    let path: PathBuf = dir.join(file);
    let mut to = File::create(&path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 << 10];
    loop {
        let n = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("the download of {file} stopped: {e}")),
        };
        hash.update(&buffer[..n]);
        to.write_all(&buffer[..n])
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    to.sync_all()
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

type Response = ureq::http::Response<ureq::Body>;

struct Client(ureq::Agent);

fn header<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
    response.headers().get(name)?.to_str().ok()
}

/// A client for `source` that follows `redirects`: HTTPS only, unless the configured server is a plain one.
fn client(source: &Source, limit: &Limit, redirects: u32) -> Client {
    let plain = matches!(source, Source::Server(url) if url.starts_with("http://"));
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(limit.time))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .max_redirects(redirects)
        .https_only(!plain)
        .http_status_as_error(false)
        .user_agent(user_agent())
        .tls_config(tls(RootCerts::PlatformVerifier))
        .build();
    Client(ureq::Agent::new_with_config(config))
}

impl Client {
    /// The answer to a `GET`, whatever its status, but for a refusal.
    fn ask(&self, url: &str) -> Result<Response, Unanswered> {
        let host = host(url);
        let response = self
            .0
            .get(url)
            .call()
            .map_err(|e| Unanswered::new(CheckFailure::Unreachable, format!("cannot reach {host}: {e}")))?;
        let limits = Limits {
            retry_after: header(&response, "retry-after"),
            remaining: header(&response, "x-ratelimit-remaining"),
            reset: header(&response, "x-ratelimit-reset"),
        };
        match refusal(response.status().as_u16(), limits, now_unix_ms()) {
            Some(wait_s) => Err(Unanswered::new(
                CheckFailure::Refused { wait_s },
                format!("{host} answered {}: again in {wait_s} s", response.status()),
            )),
            None => Ok(response),
        }
    }

    /// The body of a successful `GET`, at most `limit` long.
    fn get(&self, url: &str, limit: &Limit) -> Result<impl Read + use<>, Unanswered> {
        let response = self.ask(url)?;
        let status = response.status();
        if !status.is_success() {
            let file = url.rsplit('/').next().unwrap_or(url);
            let detail = format!("{} answered {status} for {file}", host(url));
            return Err(Unanswered::new(CheckFailure::Unusable, detail));
        }
        Ok(response.into_body().into_with_config().limit(limit.bytes).reader())
    }
}

fn now_unix_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_millis()).unwrap_or(i64::MAX)
}

fn host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_keeps_a_file_keeps_its_mark() {
        let dir = std::env::temp_dir().join(format!("zk-discard-{}", std::process::id()));
        // A folder stands for a file that cannot be removed: `remove_file` refuses it everywhere.
        let stuck = dir.join("a.zip");
        fs::create_dir_all(&stuck).unwrap();
        fs::write(dir.join(MARK), "").unwrap();
        assert!(discard(&dir).is_err());
        assert!(dir.join(MARK).exists());
        fs::remove_dir(&stuck).unwrap();
        fs::write(&stuck, "part").unwrap();
        discard(&dir).unwrap();
        assert!(!dir.exists());
    }
}
