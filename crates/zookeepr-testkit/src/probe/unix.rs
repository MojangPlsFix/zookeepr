//! The probe's terminal on Unix: stdin with canonical mode and echo off (`stty -icanon -echo min 0 time 1`), so a
//! read returns what arrived within 100 ms; the saved settings come back on drop.

use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::time::Instant;

use rustix::termios::{LocalModes, OptionalActions, SpecialCodeIndex, Termios, tcgetattr, tcsetattr};

pub struct Term {
    saved: Termios,
}

impl Term {
    pub fn open() -> Result<Term, String> {
        let stdin = std::io::stdin();
        let saved = tcgetattr(stdin.as_fd()).map_err(|err| format!("stdin is not a terminal: {err}"))?;
        let mut raw = saved.clone();
        raw.local_modes.remove(LocalModes::ICANON | LocalModes::ECHO);
        raw.special_codes[SpecialCodeIndex::VMIN] = 0;
        raw.special_codes[SpecialCodeIndex::VTIME] = 1;
        tcsetattr(stdin.as_fd(), OptionalActions::Now, &raw).map_err(|err| format!("tcsetattr: {err}"))?;
        Ok(Term { saved })
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let mut out = std::io::stdout().lock();
        out.write_all(bytes)
            .and_then(|()| out.flush())
            .map_err(|err| format!("write stdout: {err}"))
    }

    /// What arrives before `deadline`; empty once it passed.
    pub fn read(&mut self, deadline: Instant) -> Result<Vec<u8>, String> {
        let mut buf = [0u8; 4096];
        while Instant::now() < deadline {
            let n = std::io::stdin()
                .lock()
                .read(&mut buf)
                .map_err(|err| format!("read stdin: {err}"))?;
            if n > 0 {
                return Ok(buf[..n].to_vec());
            }
        }
        Ok(Vec::new())
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        let _ = tcsetattr(std::io::stdin().as_fd(), OptionalActions::Now, &self.saved);
    }
}
