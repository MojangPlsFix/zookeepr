//! Waiting for the controlling terminal to change size, for `zk-emit --screen` (a full-screen program's redraw):
//! `SIGWINCH` on Unix, a `WINDOW_BUFFER_SIZE_EVENT` console input record on Windows (ConPTY raises one on every
//! `ResizePseudoConsole`). Like a full-screen program, the terminal stops echoing input (keys sent to the tab never
//! change its screen); Windows also gets VT processing on stdout, so the screen's sequences are interpreted.

#[cfg(unix)]
mod imp {
    use signal_hook::consts::SIGWINCH;
    use signal_hook::iterator::Signals;

    pub struct Resizes(Signals);

    impl Resizes {
        pub fn new() -> std::io::Result<Resizes> {
            use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
            let stdin = std::io::stdin();
            let mut modes = tcgetattr(&stdin)?;
            modes.local_modes.remove(LocalModes::ECHO | LocalModes::ICANON);
            tcsetattr(&stdin, OptionalActions::Now, &modes)?;
            Signals::new([SIGWINCH]).map(Resizes)
        }

        /// Blocks until the next resize (resizes since the last call count as one).
        pub fn wait(&mut self) -> std::io::Result<()> {
            self.0
                .forever()
                .next()
                .map(drop)
                .ok_or_else(|| std::io::Error::other("the SIGWINCH iterator ended"))
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::{
        ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, ENABLE_WINDOW_INPUT, GetConsoleMode, GetStdHandle,
        INPUT_RECORD, ReadConsoleInputW, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode, WINDOW_BUFFER_SIZE_EVENT,
    };

    pub struct Resizes(HANDLE);

    fn check(ok: i32, what: &str) -> std::io::Result<()> {
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            return Err(std::io::Error::new(err.kind(), format!("{what}: {err}")));
        }
        Ok(())
    }

    impl Resizes {
        pub fn new() -> std::io::Result<Resizes> {
            // SAFETY: constant selectors; the handles belong to the process and are never closed here.
            let (hin, hout) = unsafe { (GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE)) };
            if [hin, hout].iter().any(|h| h.is_null() || *h == INVALID_HANDLE_VALUE) {
                return Err(std::io::Error::other("no console std handles"));
            }
            let mut mode = 0u32;
            // SAFETY: a console output handle and a live out-pointer.
            check(unsafe { GetConsoleMode(hout, &mut mode) }, "GetConsoleMode(stdout)")?;
            let out = mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
            // SAFETY: a console output handle and a mode value.
            check(unsafe { SetConsoleMode(hout, out) }, "SetConsoleMode(stdout)")?;
            // Only window events are wanted: no line input, echo or key processing.
            check(
                // SAFETY: a console input handle and a mode value.
                unsafe { SetConsoleMode(hin, ENABLE_WINDOW_INPUT) },
                "SetConsoleMode(stdin)",
            )?;
            Ok(Resizes(hin))
        }

        /// Blocks until the next resize; every other input record is dropped.
        pub fn wait(&mut self) -> std::io::Result<()> {
            loop {
                // SAFETY: INPUT_RECORD is plain data; all-zero is a valid value.
                let mut records: [INPUT_RECORD; 16] = unsafe { std::mem::zeroed() };
                let mut got = 0u32;
                // SAFETY: the buffer holds `records.len()` records and `got` is a live local.
                let read = unsafe { ReadConsoleInputW(self.0, records.as_mut_ptr(), records.len() as u32, &mut got) };
                check(read, "ReadConsoleInputW")?;
                let records = &records[..got as usize];
                if records
                    .iter()
                    .any(|r| u32::from(r.EventType) == WINDOW_BUFFER_SIZE_EVENT)
                {
                    return Ok(());
                }
            }
        }
    }
}

pub use imp::Resizes;
