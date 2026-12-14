//! Concurrent reader and writer threads on one AF_UNIX socket, at both ends, round-tripping a deterministic stream.
//!
//! Client: writer thread -> socket -> server reader thread -> channel -> server writer thread -> same socket ->
//! client reader (main thread) which regenerates the expected stream and compares every byte.

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use uds_windows::{UnixListener, UnixStream};

const SEED: u64 = 0x5eed_0006_0000_0001;

fn word(i: u64) -> u64 {
    let mut z = i.wrapping_add(SEED).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Byte `i` of the stream is byte `i % 8` of `word(i / 8)`; any slice can be regenerated from its offset alone.
fn fill(off: u64, buf: &mut [u8]) {
    let mut w = off / 8;
    let mut skip = (off % 8) as usize;
    let mut pos = 0;
    while pos < buf.len() {
        let bytes = word(w).to_le_bytes();
        let take = (8 - skip).min(buf.len() - pos);
        buf[pos..pos + take].copy_from_slice(&bytes[skip..skip + take]);
        pos += take;
        skip = 0;
        w += 1;
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn size(&mut self, max: usize, jitter: bool) -> usize {
        if jitter { 1 + (self.next() % max as u64) as usize } else { max }
    }
}

pub struct Cfg {
    pub path: PathBuf,
    pub total: u64,
    pub chunk: usize,
    pub jitter: bool,
}

pub struct Outcome {
    pub sent: u64,
    pub received: u64,
    pub server_in: u64,
    pub server_out: u64,
    pub mismatch_at: Option<u64>,
    pub secs: f64,
}

impl Outcome {
    pub fn ok(&self, total: u64) -> bool {
        self.mismatch_at.is_none()
            && self.sent == total
            && self.received == total
            && self.server_in == total
            && self.server_out == total
    }
}

fn join<T>(h: thread::JoinHandle<io::Result<T>>, what: &str) -> io::Result<T> {
    h.join().map_err(|_| io::Error::other(format!("{what} thread panicked")))?
}

pub fn run(cfg: &Cfg) -> io::Result<Outcome> {
    let _ = std::fs::remove_file(&cfg.path);
    let listener = UnixListener::bind(&cfg.path)?;
    let chunk = cfg.chunk;
    let jitter = cfg.jitter;

    let server = thread::spawn(move || -> io::Result<(u64, u64)> {
        let (s, _) = listener.accept()?;
        let w = s.try_clone()?;
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(32);
        let writer = thread::spawn(move || -> io::Result<u64> {
            let mut n = 0;
            while let Ok(b) = rx.recv() {
                (&w).write_all(&b)?;
                n += b.len() as u64;
            }
            w.shutdown(Shutdown::Write)?;
            Ok(n)
        });
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let mut buf = vec![0u8; chunk];
        let mut n = 0u64;
        loop {
            let want = rng.size(chunk, jitter);
            let k = (&s).read(&mut buf[..want])?;
            if k == 0 {
                break;
            }
            n += k as u64;
            if tx.send(buf[..k].to_vec()).is_err() {
                break;
            }
        }
        drop(tx);
        let out = join(writer, "server writer")?;
        Ok((n, out))
    });

    let client = UnixStream::connect(&cfg.path)?;
    client.set_read_timeout(Some(Duration::from_secs(120)))?;
    let cw = client.try_clone()?;
    let total = cfg.total;
    let start = Instant::now();
    let writer = thread::spawn(move || -> io::Result<u64> {
        let mut rng = Rng(0xfeed_beef_dead_0001);
        let mut buf = vec![0u8; chunk];
        let mut off = 0u64;
        while off < total {
            let n = rng.size(chunk, jitter).min((total - off) as usize);
            fill(off, &mut buf[..n]);
            (&cw).write_all(&buf[..n])?;
            off += n as u64;
        }
        cw.shutdown(Shutdown::Write)?;
        Ok(off)
    });

    let mut rng = Rng(0x0bad_cafe_0000_0007);
    let mut buf = vec![0u8; chunk];
    let mut exp = vec![0u8; chunk];
    let mut off = 0u64;
    let mut mismatch_at = None;
    loop {
        let want = rng.size(chunk, jitter);
        let k = match (&client).read(&mut buf[..want]) {
            Ok(k) => k,
            Err(e) => {
                let _ = client.shutdown(Shutdown::Both);
                eprintln!("client read error after {off} bytes: {e}");
                break;
            }
        };
        if k == 0 {
            break;
        }
        fill(off, &mut exp[..k]);
        if buf[..k] != exp[..k] {
            let i = buf[..k].iter().zip(&exp[..k]).position(|(a, b)| a != b).unwrap();
            mismatch_at = Some(off + i as u64);
            let _ = client.shutdown(Shutdown::Both);
            break;
        }
        off += k as u64;
    }
    let secs = start.elapsed().as_secs_f64();
    let sent = join(writer, "client writer").unwrap_or(0);
    let (server_in, server_out) = join(server, "server").unwrap_or((0, 0));
    let _ = std::fs::remove_file(&cfg.path);
    Ok(Outcome { sent, received: off, server_in, server_out, mismatch_at, secs })
}
