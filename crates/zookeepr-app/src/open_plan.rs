//! What "Open in editor" starts: the program the user's system has for the file, found the way the file manager is
//! ([`crate::reveal_plan`]), for the kinds of files that are only ever read. Any other opens in the plain text editor: many a
//! system runs a script instead of showing it, no list of those is ever whole, and what an agent wrote must not start because
//! the user wanted to read it. Pure.

use crate::reveal_plan;
use crate::vm::remove::HostOs;

/// Sources, texts, documents and pictures that no system runs when they are opened. Left out, though they look harmless:
/// what a browser runs (`html`, `svg`), what a runtime does (`js`, `py`, `lua`, `rb`, `java`), a table (`csv`), whose cells
/// Excel takes for formulas, and Office files with macros.
const READ: &[&str] = &[
    "adoc", "avif", "bmp", "c", "cc", "cpp", "cs", "css", "cts", "cxx", "diff", "docx", "gif", "go", "gql", "graphql",
    "h", "heic", "hh", "hpp", "ico", "jpeg", "jpg", "json", "json5", "jsonc", "jsx", "kt", "less", "lock", "log",
    "markdown", "md", "mdx", "mts", "odp", "ods", "odt", "patch", "pdf", "png", "pptx", "proto", "rs", "rst", "scss",
    "sql", "svelte", "swift", "text", "tif", "tiff", "toml", "ts", "tsx", "txt", "vue", "webp", "xlsx", "yaml", "yml",
    "zig",
];
/// What is no text and starts or installs something, so the plain editor has nothing to show of it.
const PROGRAMS: &[&str] = &[
    "appimage",
    "appx",
    "appxbundle",
    "com",
    "cpl",
    "deb",
    "dll",
    "exe",
    "img",
    "iso",
    "jar",
    "lnk",
    "msi",
    "msix",
    "msixbundle",
    "msp",
    "mst",
    "pif",
    "pyc",
    "pyo",
    "rpm",
    "scr",
    "sys",
    "vhd",
    "vhdx",
    "xll",
];
/// The plain text editors: Windows' own, and [`crate::open_path`]'s name for the one a Linux desktop has set.
const PLAIN_WINDOWS: &str = "notepad.exe";
pub const PLAIN_LINUX: &str = "gtk-launch";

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
    if READ.contains(&ending.as_str()) {
        return Ok((program, arg));
    }
    let plain = if host == HostOs::Windows {
        PLAIN_WINDOWS
    } else {
        PLAIN_LINUX
    };
    Ok((plain, arg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_never_run_goes_to_its_own_program() {
        let open = |host, path: &str| editor(host, "native", path, None).map(|(program, _)| program);
        for read in ["a.ts", "README.MD", "a.png", "x.y.rs"] {
            assert_eq!(
                open(HostOs::Windows, &format!(r"C:\src\{read}")),
                Ok("explorer.exe"),
                "{read}"
            );
            assert_eq!(open(HostOs::Linux, &format!("/src/{read}")), Ok("xdg-open"), "{read}");
        }
        let plain = [
            "a.PS1",
            "a.js",
            "setup.bat.",
            "a.vbs  ",
            "a.cmd:x.txt",
            "a.pyzw",
            "a.rbw",
            "a.ahk",
            "a.rdp",
            "a.html",
            "a.svg",
            "a.docm",
            "x.desktop",
            "Makefile",
            "a.nobody-knows",
            ".profile",
        ];
        for name in plain {
            assert_eq!(
                open(HostOs::Windows, &format!(r"C:\src\{name}")),
                Ok(PLAIN_WINDOWS),
                "{name}"
            );
            assert_eq!(open(HostOs::Linux, &format!("/src/{name}")), Ok(PLAIN_LINUX), "{name}");
        }
    }

    #[test]
    fn a_program_is_not_started() {
        for (host, path) in [
            (HostOs::Windows, r"C:\src\setup.exe"),
            (HostOs::Windows, r"C:\src\x.LNK"),
            (HostOs::Windows, r"C:\src\x.exe. "),
            (HostOs::Windows, r"C:\src\__pycache__\a.pyc"),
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
