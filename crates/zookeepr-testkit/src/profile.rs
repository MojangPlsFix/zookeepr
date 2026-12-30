//! The Windows profile of what a test starts. A shell keeps its history and settings in the profile, so a test that types
//! into one gives it a profile of its own: nothing of it goes into the user's files, and none of his files change the test.

use std::path::Path;

/// Where PSReadLine keeps the lines typed at a prompt, in a profile.
pub const HISTORY: &str = r"AppData\Roaming\Microsoft\Windows\PowerShell\PSReadLine\ConsoleHost_history.txt";

/// The variables that make `dir` the profile of a program: Windows asks `USERPROFILE` for the folders below it, .NET too.
pub fn vars(dir: &Path) -> [(&'static str, String); 5] {
    let dir = dir.display().to_string();
    [
        ("HOMEDRIVE", dir.get(..2).unwrap_or("C:").to_owned()),
        ("HOMEPATH", dir.get(2..).unwrap_or_default().to_owned()),
        ("APPDATA", format!(r"{dir}\AppData\Roaming")),
        ("LOCALAPPDATA", format!(r"{dir}\AppData\Local")),
        ("USERPROFILE", dir),
    ]
}

/// Panics unless the PowerShells of a test, whose profile was `dir`, kept `typed` there and not in the user's own history.
/// `typed` is a part of a line that no other run types.
pub fn assert_history_stays_in(dir: &Path, typed: &str) {
    let has = |profile: &Path| {
        let kept = std::fs::read(profile.join(HISTORY)).unwrap_or_default();
        String::from_utf8_lossy(&kept).contains(typed)
    };
    assert!(
        has(dir),
        "the line {typed:?} is not in the history of the test's profile"
    );
    let users = std::env::var_os("USERPROFILE").unwrap_or_default();
    assert!(
        !has(Path::new(&users)),
        "the test typed {typed:?} into the user's PowerShell history"
    );
}
