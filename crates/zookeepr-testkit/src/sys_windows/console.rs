//! The console of a program that stands in for a real harness (`zk-fake-harness`): raw UTF-8 console modes and the
//! console control events standing in for Unix signals.
#![allow(unsafe_code)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::mpsc::Sender;

use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, ENABLE_PROCESSED_INPUT, ENABLE_PROCESSED_OUTPUT,
    ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleCP, SetConsoleCtrlHandler, SetConsoleMode, SetConsoleOutputCP,
};
use windows_sys::core::BOOL;

const UTF8: u32 = 65001;

/// A console stdin is read raw for the whole run (VT input, no line editing, no echo; Ctrl+C stays a signal)
/// and both directions speak UTF-8, as the real harnesses' TUIs do. Set before the stdin reader starts.
pub fn console() {
    // SAFETY: process-owned std handles; the mode out-pointer is a live local.
    unsafe {
        let mut mode = 0u32;
        let hin = GetStdHandle(STD_INPUT_HANDLE);
        if GetConsoleMode(hin, &mut mode) != 0 {
            SetConsoleCP(UTF8);
            SetConsoleMode(hin, ENABLE_VIRTUAL_TERMINAL_INPUT | ENABLE_PROCESSED_INPUT);
        }
        let hout = GetStdHandle(STD_OUTPUT_HANDLE);
        if GetConsoleMode(hout, &mut mode) != 0 {
            SetConsoleOutputCP(UTF8);
            SetConsoleMode(
                hout,
                mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            );
        }
    }
}

/// Ctrl+C is a key like any other from now on, as an agent's composer reads it.
pub fn every_key() {
    // SAFETY: process-owned std handle.
    unsafe {
        SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), ENABLE_VIRTUAL_TERMINAL_INPUT);
    }
}

/// The console control event standing in for a Unix signal: INT is Ctrl+C, BREAK is Ctrl+Break, TERM and
/// HUP are the console closing (ConPTY torn down).
pub fn ctrl_event(name: &str) -> Result<u32, String> {
    Ok(match name.trim_start_matches("SIG") {
        "INT" => CTRL_C_EVENT,
        "BREAK" => CTRL_BREAK_EVENT,
        "TERM" | "HUP" => CTRL_CLOSE_EVENT,
        other => return Err(format!("no console event stands in for {other:?}")),
    })
}

static WANT: AtomicU32 = AtomicU32::new(u32::MAX);
static HIT: Mutex<Option<Sender<()>>> = Mutex::new(None);

unsafe extern "system" fn handler(event: u32) -> BOOL {
    if event != WANT.load(Ordering::SeqCst) {
        return 0;
    }
    if let Some(tx) = HIT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.send(());
    }
    if event == CTRL_CLOSE_EVENT {
        // Returning ends the process: let the script finish (it exits) or the system's close timeout end it.
        loop {
            std::thread::park();
        }
    }
    1
}

pub fn wait_signal(name: &str) -> Result<(), String> {
    let event = ctrl_event(name)?;
    let (tx, rx) = mpsc::channel();
    *HIT.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    WANT.store(event, Ordering::SeqCst);
    // SAFETY: a static handler function; added here, removed below.
    if unsafe { SetConsoleCtrlHandler(Some(handler), 1) } == 0 {
        return Err(format!("SetConsoleCtrlHandler: {}", std::io::Error::last_os_error()));
    }
    let _ = rx.recv();
    WANT.store(u32::MAX, Ordering::SeqCst);
    // SAFETY: as above.
    unsafe { SetConsoleCtrlHandler(Some(handler), 0) };
    Ok(())
}
