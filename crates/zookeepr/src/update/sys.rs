//! IO shell of the app's update: the requests (the usage client's `ureq` and TLS setup, redirects allowed because
//! GitHub serves files from another host) and the downloaded files. The rules are in the parent module.

use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::tls::RootCerts;
use zookeepr_proto::release::{MARK, Source, Version};

use super::{CHECK, FETCH, SUMS, answer, file_url, files, list_url, verify};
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

/// `zookeepr update check` and `zookeepr update fetch <version> <dir>`; the exit code. An error is one line on stderr.
pub fn run(args: &[String]) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        [CHECK] => check(),
        [FETCH, version, dir] => fetch(version, Path::new(dir)),
        _ => {
            eprintln!("usage: zookeepr update check | fetch <version> <dir>");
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

fn source() -> Result<Source, String> {
    Source::of(|key| std::env::var(key).ok()).ok_or_else(|| "this instance does not look for updates".to_owned())
}

fn check() -> Result<(), String> {
    let source = source()?;
    let running = Version::parse(VERSION).ok_or_else(|| format!("{VERSION} is no released version"))?;
    let mut body = Vec::new();
    client(&source, &SMALL)
        .get(&list_url(&source), &SMALL)?
        .read_to_end(&mut body)
        .map_err(|e| format!("cannot read the release list: {e}"))?;
    let answer = serde_json::to_string(&answer(&body, &running)?).map_err(|e| e.to_string())?;
    println!("{answer}");
    Ok(())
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
    let mut from = client(source, limit).get(&file_url(source, version, file), limit)?;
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

struct Client(ureq::Agent);

/// A client for `source`: HTTPS only, unless the configured server is a plain one.
fn client(source: &Source, limit: &Limit) -> Client {
    let plain = matches!(source, Source::Server(url) if url.starts_with("http://"));
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(limit.time))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .max_redirects(REDIRECTS)
        .https_only(!plain)
        .http_status_as_error(false)
        .user_agent(user_agent())
        .tls_config(tls(RootCerts::PlatformVerifier))
        .build();
    Client(ureq::Agent::new_with_config(config))
}

impl Client {
    /// The body of a successful `GET`, at most `limit` long.
    fn get(&self, url: &str, limit: &Limit) -> Result<impl Read + use<>, String> {
        let host = url.split('/').nth(2).unwrap_or(url);
        let response = self
            .0
            .get(url)
            .call()
            .map_err(|e| format!("cannot reach {host}: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            let file = url.rsplit('/').next().unwrap_or(url);
            return Err(format!("{host} answered {status} for {file}"));
        }
        Ok(response.into_body().into_with_config().limit(limit.bytes).reader())
    }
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
