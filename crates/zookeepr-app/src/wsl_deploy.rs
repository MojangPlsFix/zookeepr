//! The WSL deploy's IO (M1.W2, D54): hashes the bundled `linux/zookeepr`, runs the embedded script's `check` and,
//! when needed, `deploy` call through `wsl.exe` (no window, in the app's bridge job, 45 s each), pipes the binary,
//! and hands the bridge its argv. Decisions live in `vm/deploy.rs`.
//!
//! A [`Deploy`] runs on its connection's starter thread, never on the UI thread: a call is a `wsl.exe` round trip
//! (≈ 100 ms, seconds when it boots the distro). Script stderr lines land in `app.log` as `deploy[<distro>] …`.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};

use crate::vm::deploy::{self, Bundle, Mode, Step};

/// Deadline of one `check` or `deploy` call (PLAN §WSL deploy step 1; the app's connect deadline is also 45 s).
pub const CALL_TIMEOUT: Duration = Duration::from_secs(45);
const POLL: Duration = Duration::from_millis(10);
const THREAD_STACK: usize = 128 << 10;

/// `%SystemRoot%\System32\wsl.exe`: an absolute path, so a `PATH` entry cannot substitute another `wsl.exe`.
pub fn wsl_exe() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("wsl.exe"))
        .unwrap_or_else(|| PathBuf::from("wsl.exe"))
}

/// The static Linux `zookeepr` that the app brings for distros and servers: `linux/zookeepr` beside it (the Windows zip, `just
/// win`). The Linux package has none, since its own `zookeepr` beside the app is that program (D55).
pub fn bundled_core(app_exe: Option<&Path>) -> PathBuf {
    bundled_core_of(cfg!(windows), app_exe)
}

/// [`bundled_core`] of an app that runs on Windows or on Linux.
pub fn bundled_core_of(windows: bool, app_exe: Option<&Path>) -> PathBuf {
    let dir = app_exe.and_then(Path::parent).unwrap_or_else(|| Path::new("."));
    let bundled = dir.join("linux").join("zookeepr");
    if windows || bundled.is_file() {
        bundled
    } else {
        dir.join("zookeepr")
    }
}

/// Whether the Linux program in `file` needs the libraries of the system it was built on: it names a loader
/// (`PT_INTERP`). Such a development build runs here and perhaps nowhere else.
fn needs_libraries(file: &mut (impl Read + Seek)) -> io::Result<bool> {
    const PT_INTERP: u32 = 3;
    let mut header = [0u8; 64];
    if file.read_exact(&mut header).is_err() || !header.starts_with(b"\x7fELF\x02\x01") {
        return Ok(false);
    }
    let field = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
    let (size, count) = (field(54), field(56));
    let table = header[32..40].iter().rev().fold(0u64, |n, &b| n << 8 | u64::from(b));
    for at in 0..u64::from(count) {
        file.seek(SeekFrom::Start(table.saturating_add(at * u64::from(size))))?;
        let mut kind = [0u8; 4];
        file.read_exact(&mut kind)?;
        if u32::from_le_bytes(kind) == PT_INTERP {
            return Ok(true);
        }
    }
    Ok(false)
}

/// FNV-1a 32, streamed (the daemon launcher's `hash8` of a versioned copy).
struct Fnv32(u32);

impl Fnv32 {
    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u32::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0193);
        }
    }

    fn hash8(&self) -> String {
        format!("{:08x}", self.0)
    }
}

impl Default for Fnv32 {
    fn default() -> Self {
        Fnv32(0x811c_9dc5)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A value worked out from one file, kept for the app's life while the file is unchanged (path, length, mtime).
pub(crate) struct FileMemo<T>(Mutex<Option<Kept<T>>>);

struct Kept<T> {
    path: PathBuf,
    stamp: (u64, Option<SystemTime>),
    value: T,
}

impl<T: Clone> FileMemo<T> {
    pub(crate) const fn new() -> Self {
        FileMemo(Mutex::new(None))
    }

    /// The value for the file at `path`: the kept one while that file is unchanged, else `compute`'s.
    pub(crate) fn get(&self, path: &Path, compute: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        let meta = std::fs::metadata(path)?;
        let stamp = (meta.len(), meta.modified().ok());
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(kept) = kept.as_ref()
            && kept.path == path
            && kept.stamp == stamp
        {
            return Ok(kept.value.clone());
        }
        let value = compute(path)?;
        *kept = Some(Kept {
            path: path.to_owned(),
            stamp,
            value: value.clone(),
        });
        Ok(value)
    }
}

/// The build the core binary at `path` reports, for app version `version`: `<ver>+<hash8>`
/// ([`deploy::core_build`]).
pub fn core_build_of(path: &Path, version: &str) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut fnv = Fnv32::default();
    let mut buf = vec![0u8; 256 << 10];
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(deploy::core_build(version, &fnv.hash8())),
            n => fnv.update(&buf[..n]),
        }
    }
}

/// Length, SHA-256 and `<ver>-<hash8>` of the file at `path`, for app version `version`.
pub fn hash_bundle(path: &Path, version: &str) -> io::Result<Bundle> {
    let mut file = File::open(path)?;
    let mut sha = Sha256::new();
    let mut fnv = Fnv32::default();
    let mut len = 0u64;
    let mut buf = vec![0u8; 256 << 10];
    loop {
        match file.read(&mut buf)? {
            0 => break,
            n => {
                sha.update(&buf[..n]);
                fnv.update(&buf[..n]);
                len += n as u64;
            }
        }
    }
    let hash8 = fnv.hash8();
    Ok(Bundle {
        len,
        sha256: hex(&sha.finalize()),
        key: deploy::version_key(version, &hash8),
        build: deploy::core_build(version, &hash8),
    })
}

/// [`hash_bundle`] for this app's version, hashed once per file version (path, length, mtime) for the app's life.
pub fn bundle(path: &Path) -> io::Result<Bundle> {
    static BUNDLE: FileMemo<Bundle> = FileMemo::new();
    BUNDLE.get(path, |path| {
        // The app's own `zookeepr` in the place of a bundled one.
        let app = std::env::current_exe().ok();
        let own = app.is_some_and(|app| app.parent() == path.parent());
        if own && needs_libraries(&mut File::open(path)?)? {
            return Err(io::Error::new(io::ErrorKind::InvalidData, DEV_BUILD));
        }
        hash_bundle(path, env!("CARGO_PKG_VERSION"))
    })
}

/// Why this app cannot put its own `zookeepr` anywhere else.
pub const DEV_BUILD: &str = "This is a development build of zookeepr that runs only on this computer. Servers need the \
                             static one: run just e2e-build-wsl, or use a release";

/// A finished script call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The result of [`Deploy::ensure`]: the binary is in place and linked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Absolute deploy root inside the distro.
    pub root: String,
    /// `<ver>-<hash8>`.
    pub key: String,
    /// `<ver>+<hash8>`: the build the deployed core reports in `welcome`.
    pub build: String,
    /// Whether the `deploy` call ran (the binary was missing or corrupt).
    pub deployed: bool,
}

/// How to deploy into, and bridge to, one distro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deploy {
    /// The distro name, for `app.log` (`deploy[<label>]`).
    pub label: String,
    /// `wsl.exe` (tests: any program that runs the rest of the argv inside the target).
    pub program: PathBuf,
    /// Arguments before the script or bridge argv: `-d <distro> --exec`.
    pub prefix: Vec<OsString>,
    /// The bundled `linux/zookeepr`.
    pub bundle: PathBuf,
    /// The deploy root relative to `$HOME` ([`deploy::root`]).
    pub root: String,
    /// A Windows-side `ZOOKEEPR_HOME` is set: the bridge carries `ZOOKEEPR_HOME=<root>`.
    pub isolated: bool,
}

impl Deploy {
    /// `distro`'s deploy of `bundle`, under the isolated root of `windows_home` when the app runs with
    /// `ZOOKEEPR_HOME` (absolute).
    pub fn wsl(distro: &str, bundle: PathBuf, windows_home: Option<&str>) -> Deploy {
        Deploy {
            label: distro.to_owned(),
            program: wsl_exe(),
            prefix: ["-d", distro, "--exec"].map(OsString::from).to_vec(),
            bundle,
            root: deploy::root(windows_home),
            isolated: windows_home.is_some(),
        }
    }

    /// The script call `mode` for `bundle`, with piped stdio.
    pub fn command(&self, mode: Mode, bundle: &Bundle) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.prefix)
            .args(deploy::script_args(mode, &self.root, bundle))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    /// The bridge's arguments after `program` once `outcome` is in place.
    pub fn bridge_args(&self, outcome: &Outcome) -> Vec<OsString> {
        self.prefix
            .iter()
            .cloned()
            .chain(
                deploy::bridge_args(&outcome.root, &outcome.key, self.isolated, &allowed_flags())
                    .into_iter()
                    .map(OsString::from),
            )
            .collect()
    }

    /// Whether zookeepr was put there before; `None` when that cannot be told. It runs a program there, which would start a
    /// stopped distro, and writes nothing.
    pub fn is_there(&self) -> Option<bool> {
        let bundle = bundle(&self.bundle).ok()?;
        let done = run(self.command(Mode::Look, &bundle), None::<File>, CALL_TIMEOUT).ok()?;
        deploy::is_there(done.success, &done.stdout)
    }

    /// Runs `check`, and `deploy` with the bundle on stdin when the binary is missing or corrupt (D54, P3). Every
    /// script stderr line is logged; an error is the reason the connect attempt fails. `sending`: the bundle goes there.
    pub fn ensure(&self, sending: impl Fn()) -> Result<Outcome, String> {
        let bundle = bundle(&self.bundle).map_err(|e| format!("{}: {e}", self.bundle.display()))?;
        let mut mode = Mode::Check;
        loop {
            let input = match mode {
                Mode::Look | Mode::Check => None,
                Mode::Deploy => Some(File::open(&self.bundle).map_err(|e| format!("{}: {e}", self.bundle.display()))?),
            };
            let done = run(
                self.command(mode, &bundle),
                input.map(|f| f.take(bundle.len)),
                CALL_TIMEOUT,
            )?;
            for line in done.stderr.lines().map(str::trim_end).filter(|l| !l.is_empty()) {
                tracing::warn!(target: "deploy", "deploy[{}] {line}", self.label);
            }
            match deploy::next(mode, done.success, &done.stdout, &done.stderr) {
                Step::Run(again) => {
                    mode = again;
                    sending();
                }
                Step::Bridge(root) => {
                    if mode == Mode::Deploy {
                        tracing::info!(target: "deploy", "deploy[{}] deployed {} into {root}", self.label, bundle.key);
                    }
                    return Ok(Outcome {
                        root,
                        key: bundle.key,
                        build: bundle.build,
                        deployed: mode == Mode::Deploy,
                    });
                }
                Step::Failed(why) => return Err(format!("deploy[{}] {why}", self.label)),
            }
        }
    }
}

/// Starts `cmd`: on Windows without a window and in the app's bridge job.
pub(crate) fn spawn(cmd: &mut Command) -> io::Result<Child> {
    #[cfg(windows)]
    {
        crate::win_job::spawn(cmd)
    }
    #[cfg(not(windows))]
    {
        cmd.spawn()
    }
}

fn collect(name: &str, mut from: impl Read + Send + 'static) -> io::Result<thread::JoinHandle<Vec<u8>>> {
    thread::Builder::new()
        .name(name.to_owned())
        .stack_size(THREAD_STACK)
        .spawn(move || {
            let mut buf = Vec::new();
            let _ = from.read_to_end(&mut buf);
            buf
        })
}

/// Runs `cmd` (stdio piped), feeding `input` to its stdin (closed at once without), and waits up to `timeout`;
/// a call past it is killed. `Err` only when it cannot start or times out.
pub fn run(mut cmd: Command, input: Option<impl Read + Send + 'static>, timeout: Duration) -> Result<Finished, String> {
    let label = cmd.get_program().to_string_lossy().into_owned();
    let mut child = spawn(&mut cmd).map_err(|e| format!("cannot start {label}: {e}"))?;
    let stdin = child.stdin.take();
    let pipes = (child.stdout.take(), child.stderr.take());
    let started = (|| {
        let feeder = match (input, stdin) {
            (Some(mut input), Some(mut stdin)) => Some(
                thread::Builder::new()
                    .name("zk-deploy-in".to_owned())
                    .stack_size(THREAD_STACK)
                    .spawn(move || {
                        // The script reports a short pipe itself; a write error here only means it exited early.
                        let _ = io::copy(&mut input, &mut stdin);
                    })?,
            ),
            _ => None,
        };
        let (Some(stdout), Some(stderr)) = pipes else {
            return Err(io::Error::other("no stdio pipes"));
        };
        Ok((
            feeder,
            collect("zk-deploy-out", stdout)?,
            collect("zk-deploy-err", stderr)?,
        ))
    })();
    let (feeder, stdout, stderr) = match started {
        Ok(threads) => threads,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{label}: {e}"));
        }
    };
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() >= deadline => break Err(format!("timed out after {}s", timeout.as_secs())),
            Ok(None) => thread::sleep(POLL),
            Err(e) => break Err(format!("wait failed: {e}")),
        }
    };
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Some(feeder) = feeder {
        let _ = feeder.join();
    }
    let text = |h: thread::JoinHandle<Vec<u8>>| String::from_utf8_lossy(&h.join().unwrap_or_default()).into_owned();
    let (stdout, stderr) = (text(stdout), text(stderr));
    let status = status.map_err(|why| format!("{label}: {why}"))?;
    Ok(Finished {
        success: status.success(),
        stdout,
        stderr,
    })
}

/// The [`deploy::FORWARDED_FLAGS`] this app runs with set to `1`.
pub(crate) fn allowed_flags() -> Vec<&'static str> {
    deploy::FORWARDED_FLAGS
        .into_iter()
        .filter(|flag| std::env::var(flag).is_ok_and(|value| value == zookeepr_proto::layout::ALLOW_VALUE))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_hashes_length_sha256_and_fnv_key() {
        let dir = std::env::temp_dir().join(format!("zk-bundle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("zookeepr");
        std::fs::write(&file, b"abc").unwrap();
        let b = hash_bundle(&file, "0.1.0").unwrap();
        assert_eq!(b.len, 3);
        assert_eq!(
            b.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // FNV-1a 32 of "abc".
        assert_eq!(b.key, "0.1.0-1a47e90b");
        assert_eq!(b.build, "0.1.0+1a47e90b");
        assert_eq!(core_build_of(&file, "0.1.0").unwrap(), b.build);
        assert_eq!(bundle(&file).unwrap().len, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_that_names_a_loader_is_told_apart() {
        // An ELF header, then one program header of `kind`.
        let elf = |kind: u8| {
            let mut file = vec![0u8; 64 + 56];
            file[..6].copy_from_slice(b"\x7fELF\x02\x01");
            (file[32], file[54], file[56], file[64]) = (64, 56, 1, kind);
            io::Cursor::new(file)
        };
        assert!(needs_libraries(&mut elf(3)).unwrap());
        assert!(!needs_libraries(&mut elf(1)).unwrap());
        assert!(!needs_libraries(&mut io::Cursor::new(b"#!/bin/sh\n")).unwrap());
        let mut cut = elf(3).into_inner();
        cut.truncate(64);
        assert!(needs_libraries(&mut io::Cursor::new(cut)).is_err());
    }
}
