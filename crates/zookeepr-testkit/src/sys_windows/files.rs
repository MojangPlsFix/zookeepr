//! Files for tests: who holds a path open, and whether a path is an `AF_UNIX` socket.
#![allow(unsafe_code)]

use std::io;
use std::mem::size_of;
use std::path::Path;

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FindClose, FindFirstFileW, WIN32_FIND_DATAW,
};

use super::wide;

/// The reparse tag of an `AF_UNIX` socket file.
const IO_REPARSE_TAG_AF_UNIX: u32 = 0x8000_0023;

/// The processes other than this one with a handle open on `path`, a file or a directory (a process's working
/// directory counts): `FileProcessIdsUsingFileInformation`, what Restart Manager asks NTFS. For naming whoever
/// makes a delete fail with a sharing violation.
pub fn pids_using(path: &Path) -> io::Result<Vec<u32>> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Wdk::Storage::FileSystem::{FileProcessIdsUsingFileInformation, NtQueryInformationFile};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

    // Attribute-only access is not checked against other handles' share modes.
    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    // `{ ULONG NumberOfProcessIdsInList; ULONG_PTR ProcessIdList[]; }`: the count, padded to a pointer, then the ids.
    let mut buf = vec![0usize; 1024];
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: a valid handle; `buf` holds the given number of writable, pointer-aligned bytes.
    let status = unsafe {
        NtQueryInformationFile(
            file.as_raw_handle(),
            &raw mut status_block,
            buf.as_mut_ptr().cast(),
            (buf.len() * size_of::<usize>()) as u32,
            FileProcessIdsUsingFileInformation,
        )
    };
    if status < 0 {
        return Err(io::Error::other(format!(
            "NtQueryInformationFile: NTSTATUS {status:#x}"
        )));
    }
    let count = (buf[0] as u32 as usize).min(buf.len() - 1);
    let me = std::process::id();
    Ok(buf[1..=count]
        .iter()
        .map(|&pid| pid as u32)
        .filter(|&pid| pid != me)
        .collect())
}

/// Whether `path` is an `AF_UNIX` socket file (`None` when nothing is there).
pub fn is_socket(path: &Path) -> Option<bool> {
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: the name is NUL-terminated and `data` writable; the search handle is closed below.
    let find = unsafe { FindFirstFileW(wide(path.as_os_str()).as_ptr(), &raw mut data) };
    if find == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: a valid search handle, closed once.
    unsafe { FindClose(find) };
    Some(data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && data.dwReserved0 == IO_REPARSE_TAG_AF_UNIX)
}
