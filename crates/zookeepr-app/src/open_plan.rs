//! What "Open in editor" starts: the program the user's system has for the file, found the way the file manager is
//! ([`crate::reveal_plan`]). A file its system would run instead of showing (a program, a script) is never handed to it:
//! what an agent wrote must not start because the user wanted to read it. Pure.

use crate::reveal_plan;
use crate::vm::remove::HostOs;

/// Text that Windows runs when it is opened: the plain editor shows it.
const SCRIPTS: &[&str] = &[
    "bat", "cmd", "hta", "inf", "js", "jse", "mjs", "cjs", "msc", "pl", "ps1", "psm1", "psd1", "py", "pyw", "pyz",
    "rb", "reg", "sct", "sh", "bash", "url", "vb", "vbe", "vbs", "ws", "wsc", "wsf", "wsh", "website", "xbap",
];
/// What starts or installs something on any system.
const PROGRAMS: &[&str] = &[
    "appimage",
    "application",
    "appref-ms",
    "appx",
    "appxbundle",
    "chm",
    "com",
    "cpl",
    "deb",
    "desktop",
    "diagcab",
    "dll",
    "exe",
    "gadget",
    "hlp",
    "img",
    "iso",
    "jar",
    "jnlp",
    "lnk",
    "msi",
    "msix",
    "msixbundle",
    "msp",
    "mst",
    "pif",
    "rpm",
    "run",
    "scf",
    "scr",
    "search-ms",
    "settingcontent-ms",
    "sys",
    "theme",
    "themepack",
    "vhd",
    "vhdx",
    "xll",
];

/// The program and argument that open file `path` of environment `env`.
pub fn editor(
    host: HostOs,
    env: &str,
    path: &str,
    automount_root: Option<&str>,
) -> Result<(&'static str, String), String> {
    let (program, arg) = reveal_plan::reveal(host, env, path, automount_root)?;
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    // Windows drops dots and spaces at the end, and reads what is behind a colon as a stream of the file before it.
    let name = name.split(':').next().unwrap_or(name).trim_end_matches(['.', ' ']);
    let ending = name
        .rsplit_once('.')
        .map(|(_, ending)| ending.to_ascii_lowercase())
        .unwrap_or_default();
    if PROGRAMS.contains(&ending.as_str()) {
        return Err(format!("{name} is a program, which opening would start"));
    }
    if host == HostOs::Windows && SCRIPTS.contains(&ending.as_str()) {
        return Ok(("notepad.exe", arg));
    }
    Ok((program, arg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_opens_in_its_program_and_a_script_in_the_plain_editor() {
        let open = |host, path: &str| editor(host, "native", path, None).map(|(program, _)| program);
        assert_eq!(open(HostOs::Windows, r"C:\src\a.ts"), Ok("explorer.exe"));
        assert_eq!(open(HostOs::Windows, r"C:\src\Makefile"), Ok("explorer.exe"));
        assert_eq!(open(HostOs::Linux, "/src/a.py"), Ok("xdg-open"));
        for script in ["a.PS1", "a.js", "a.py", "setup.bat.", "a.vbs  ", "a.cmd:x.txt"] {
            assert_eq!(
                open(HostOs::Windows, &format!(r"C:\src\{script}")),
                Ok("notepad.exe"),
                "{script}"
            );
        }
    }

    #[test]
    fn a_program_is_not_started() {
        for (host, path) in [
            (HostOs::Windows, r"C:\src\setup.exe"),
            (HostOs::Windows, r"C:\src\x.LNK"),
            (HostOs::Windows, r"C:\src\x.exe. "),
            (HostOs::Linux, "/src/x.desktop"),
            (HostOs::Linux, "/src/x.AppImage"),
        ] {
            assert!(editor(host, "native", path, None).is_err(), "{path}");
        }
        assert!(editor(HostOs::Windows, "wsl:Arch", "/home/n/x.exe", None).is_err());
        assert!(
            editor(HostOs::Windows, "ssh:build", "/src/a.ts", None).is_err(),
            "nothing of a server"
        );
    }
}
