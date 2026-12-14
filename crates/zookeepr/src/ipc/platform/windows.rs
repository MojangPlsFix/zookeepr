//! Windows: the `AF_UNIX` server with its owner-only DACL (AC-SEC-04/05) is not implemented yet, so binding fails
//! with `Unsupported` and `core serve` exits 1 with that reason. No socket value can exist: each type wraps an
//! uninhabited field, so every method taking one is unreachable by construction.

use std::io::{self, Read, Write};
use std::path::Path;

use super::PathKind;

#[derive(Debug)]
enum Never {}

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "the core socket server is not implemented on Windows yet",
    )
}

#[derive(Debug)]
pub struct Listener {
    never: Never,
}

#[derive(Debug)]
pub struct Stream {
    never: Never,
}

impl Read for Stream {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        match self.never {}
    }
}

impl Write for Stream {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        match self.never {}
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.never {}
    }
}

pub fn sys_euid() -> u32 {
    0
}

pub fn sys_bind_owner_only(_path: &Path) -> io::Result<Listener> {
    Err(unsupported())
}

pub fn sys_accept(listener: &Listener) -> io::Result<Stream> {
    match listener.never {}
}

pub fn sys_connect(_path: &Path) -> io::Result<Stream> {
    Err(unsupported())
}

pub fn sys_try_clone(stream: &Stream) -> io::Result<Stream> {
    match stream.never {}
}

pub fn sys_shutdown(stream: &Stream) -> io::Result<()> {
    match stream.never {}
}

pub fn sys_path_kind(path: &Path) -> io::Result<PathKind> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(PathKind::Other),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(PathKind::Missing),
        Err(err) => Err(err),
    }
}

pub fn sys_peer_uid(stream: &Stream) -> io::Result<u32> {
    match stream.never {}
}
