//! The probe's terminal on Windows (from the M0.S4 prototype): the console input mode is exactly
//! `ENABLE_VIRTUAL_TERMINAL_INPUT` (no echo, no line input, no processed input), the output gains VT processing,
//! typeahead is flushed, and both modes come back on drop. Replies arrive as key events; their characters are read
//! back as UTF-8.
#![allow(unsafe_code)]

use std::time::Instant;

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::WriteFile;
use windows_sys::Win32::System::Console::{
    ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
    FlushConsoleInputBuffer, GetConsoleMode, GetStdHandle, INPUT_RECORD, KEY_EVENT, ReadConsoleInputW,
    STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

pub struct Term {
    hin: HANDLE,
    hout: HANDLE,
    in_mode: u32,
    out_mode: u32,
    /// UTF-16 units read but not returned yet (a trailing high surrogate).
    pending: Vec<u16>,
}

fn last_error(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

impl Term {
    pub fn open() -> Result<Term, String> {
        // SAFETY: GetStdHandle takes a constant selector and returns a handle owned by the process (not closed here).
        let (hin, hout) = unsafe { (GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE)) };
        if [hin, hout].iter().any(|h| h.is_null() || *h == INVALID_HANDLE_VALUE) {
            return Err("no console std handles".to_owned());
        }
        let (mut in_mode, mut out_mode) = (0u32, 0u32);
        // SAFETY: valid handles from GetStdHandle; the out-pointers are live locals.
        if unsafe { GetConsoleMode(hin, &mut in_mode) } == 0 {
            return Err(last_error("stdin is not a console (GetConsoleMode)"));
        }
        // SAFETY: as above.
        if unsafe { GetConsoleMode(hout, &mut out_mode) } == 0 {
            return Err(last_error("stdout is not a console (GetConsoleMode)"));
        }
        // SAFETY: a valid console input handle and a mode value.
        if unsafe { SetConsoleMode(hin, ENABLE_VIRTUAL_TERMINAL_INPUT) } == 0 {
            return Err(last_error("SetConsoleMode(stdin)"));
        }
        // From here on, drop restores both modes.
        let term = Term {
            hin,
            hout,
            in_mode,
            out_mode,
            pending: Vec::new(),
        };
        let out = out_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        // SAFETY: a valid console output handle and a mode value.
        if unsafe { SetConsoleMode(hout, out) } == 0 {
            return Err(last_error("SetConsoleMode(stdout)"));
        }
        // Typeahead (the Enter that started the probe) is not a reply.
        // SAFETY: a valid console input handle.
        unsafe { FlushConsoleInputBuffer(hin) };
        Ok(term)
    }

    pub fn write(&mut self, mut bytes: &[u8]) -> Result<(), String> {
        while !bytes.is_empty() {
            let mut n = 0u32;
            let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            // SAFETY: `bytes` is valid for `len` bytes, `n` is a live local, no OVERLAPPED (synchronous handle).
            if unsafe { WriteFile(self.hout, bytes.as_ptr(), len, &mut n, std::ptr::null_mut()) } == 0 {
                return Err(last_error("WriteFile(stdout)"));
            }
            bytes = &bytes[n as usize..];
        }
        Ok(())
    }

    /// The characters of key-down events read before `deadline` (empty once it passed), as UTF-8.
    pub fn read(&mut self, deadline: Instant) -> Result<Vec<u8>, String> {
        let ms = deadline.saturating_duration_since(Instant::now()).as_millis();
        let ms = u32::try_from(ms).unwrap_or(u32::MAX - 1);
        // SAFETY: a valid console input handle.
        if unsafe { WaitForSingleObject(self.hin, ms) } != WAIT_OBJECT_0 {
            return Ok(Vec::new());
        }
        // SAFETY: INPUT_RECORD is plain data; all-zero is a valid value.
        let mut records: [INPUT_RECORD; 128] = unsafe { std::mem::zeroed() };
        let mut got = 0u32;
        // SAFETY: the buffer holds `records.len()` records and `got` is a live local.
        if unsafe { ReadConsoleInputW(self.hin, records.as_mut_ptr(), records.len() as u32, &mut got) } == 0 {
            return Err(last_error("ReadConsoleInputW"));
        }
        for record in &records[..got as usize] {
            if u32::from(record.EventType) != KEY_EVENT {
                continue;
            }
            // SAFETY: EventType says the union holds a KEY_EVENT_RECORD.
            let key = unsafe { record.Event.KeyEvent };
            // SAFETY: both union members are a u16; UnicodeChar is the one ReadConsoleInputW fills.
            let unit = unsafe { key.uChar.UnicodeChar };
            if key.bKeyDown != 0 && unit != 0 {
                for _ in 0..key.wRepeatCount.max(1) {
                    self.pending.push(unit);
                }
            }
        }
        // A trailing high surrogate waits for its pair.
        let keep = usize::from(self.pending.last().is_some_and(|u| (0xD800..0xDC00).contains(u)));
        let take = self.pending.len() - keep;
        let text = String::from_utf16_lossy(&self.pending[..take]);
        self.pending.drain(..take);
        Ok(text.into_bytes())
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        // SAFETY: the handles and modes saved by `open`.
        unsafe {
            SetConsoleMode(self.hin, self.in_mode);
            SetConsoleMode(self.hout, self.out_mode);
        }
    }
}
