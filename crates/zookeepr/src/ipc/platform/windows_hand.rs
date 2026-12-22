//! Windows: the hand-over to another program (the resume helper's agent, D41; the build the terminals' `zookeepr`
//! forwards to): Windows has no `exec`, so the process runs the program in its console and waits, ignoring the
//! console's Ctrl+C meanwhile.
#![allow(unsafe_code)]

use std::io;

use windows_sys::core::BOOL;

/// Ignores Ctrl+C and Ctrl+Break in this process only (unlike `SetConsoleCtrlHandler(NULL, TRUE)`, which children
/// inherit): the program it waits for gets them.
unsafe extern "system" fn ignore_ctrl(event: u32) -> BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    BOOL::from(matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT))
}

/// Runs `cmd` in this console until it ends and returns its exit code (the resume helper, D41: Windows has no
/// `exec`), ignoring Ctrl+C and Ctrl+Break meanwhile so they reach the program and not this waiting process.
pub fn sys_hand_over(cmd: &mut std::process::Command) -> io::Result<i32> {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    // SAFETY: `ignore_ctrl` is a valid handler for the life of the process; it is removed again below.
    if unsafe { SetConsoleCtrlHandler(Some(ignore_ctrl), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let status = cmd.status();
    // SAFETY: removes the handler added above.
    unsafe { SetConsoleCtrlHandler(Some(ignore_ctrl), 0) };
    Ok(status?.code().unwrap_or(1))
}

/// [`sys_hand_over`] for the terminals' `zookeepr` ([`crate::serving`]), whose program ends with it, as after an
/// `exec`: a caller that ends the process it started (a hook's timeout) must not leave that program running with its
/// pipes. The job lets what breaks away (a core, a keeper) outlive both ([`super::sys_own_job`]). A caller's own job
/// may allow no job inside it: the program then runs without one, as a core does.
pub fn sys_forward(cmd: &mut std::process::Command) -> io::Result<i32> {
    let _job = super::sys_own_job().ok();
    sys_hand_over(cmd)
}
