//! What "Open in editor" starts. A picture or a document goes to the program the user's system has for it, found the way the
//! file manager is ([`crate::reveal_plan`]); any other file to his editor ([`crate::editor_plan`]). Without one the kinds of
//! files that are only ever read go to their own program. Any other then opens in the plain text editor: many a system
//! runs a script instead of showing it, no list of those is ever whole, and what an agent wrote must not start because
//! the user wanted to read it. Pure.

use crate::editor_plan::{Editor, Start};
use crate::reveal_plan;
use crate::vm::remove::HostOs;

/// Documents and pictures, of which an editor for text shows nothing.
const DOCUMENTS: &[&str] = &[
    "avif", "bmp", "docx", "gif", "heic", "ico", "jpeg", "jpg", "odp", "ods", "odt", "pdf", "png", "pptx", "tif",
    "tiff", "webp", "xlsx",
];
/// Sources and texts that no system runs when they are opened. Left out, though they look harmless:
/// what a browser runs (`html`, `svg`), what a runtime does (`js`, `py`, `lua`, `rb`, `java`), a table (`csv`), whose cells
/// Excel takes for formulas, and Office files with macros.
const READ: &[&str] = &[
    "adoc", "c", "cc", "cpp", "cs", "css", "cts", "cxx", "diff", "go", "gql", "graphql", "h", "hh", "hpp", "json",
    "json5", "jsonc", "jsx", "kt", "less", "lock", "log", "markdown", "md", "mdx", "mts", "patch", "proto", "rs",
    "rst", "scss", "sql", "svelte", "swift", "text", "toml", "ts", "tsx", "txt", "vue", "yaml", "yml", "zig",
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

/// The ending that says what the file `path` is, in small letters, and its name.
fn kind(path: &str) -> (&str, String) {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    // Windows drops dots and spaces at the end, and reads what is behind a colon as a stream of the file before it.
    let name = name.split(':').next().unwrap_or(name).trim_end_matches(['.', ' ']);
    let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase());
    (name, ending.unwrap_or_default())
}

/// Whether the file `path` is one for the user's editor.
pub fn for_editor(path: &str) -> bool {
    let (_, ending) = kind(path);
    !DOCUMENTS.contains(&ending.as_str()) && !PROGRAMS.contains(&ending.as_str())
}

/// The Explorer's one argument as its command line has it, quoted always: it takes a comma for the end of a path, and
/// what stands before one may be a program. `None` for any other program, whose arguments are quoted as usual. No path of
/// Windows holds a quote; an error where one claims to.
pub fn explorer_line(start: &Start) -> Option<Result<String, String>> {
    let [path] = start.args.as_slice() else { return None };
    (start.program == reveal_plan::EXPLORER).then(|| match path.contains('"') {
        true => Err(format!("{path} is no path of Windows")),
        false => Ok(format!("\"{path}\"")),
    })
}

/// What opens file `path` of environment `env`, in `editor` at `line` where that is for it.
pub fn open(
    host: HostOs,
    env: &str,
    path: &str,
    automount_root: Option<&str>,
    editor: Option<&Editor>,
    line: Option<u32>,
) -> Result<Start, String> {
    let system = reveal_plan::reveal(host, env, path, automount_root)?;
    let [whole] = system.args.as_slice() else {
        return Ok(system);
    };
    let (name, ending) = kind(path);
    if PROGRAMS.contains(&ending.as_str()) {
        return Err(format!("{name} is a program, which opening would start"));
    }
    if DOCUMENTS.contains(&ending.as_str()) {
        return Ok(system);
    }
    if let Some(editor) = editor {
        return Ok(editor.start(whole, line));
    }
    if READ.contains(&ending.as_str()) {
        return Ok(system);
    }
    let plain = if host == HostOs::Windows {
        PLAIN_WINDOWS
    } else {
        PLAIN_LINUX
    };
    Ok(Start::new(plain, whole))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_plan::{Here, find};

    #[test]
    fn only_what_is_never_run_goes_to_its_own_program() {
        let opened = |host, path: &str| open(host, "native", path, None, None, None).map(|start| start.program);
        for read in ["a.ts", "README.MD", "a.png", "x.y.rs"] {
            assert_eq!(
                opened(HostOs::Windows, &format!(r"C:\src\{read}")),
                Ok("explorer.exe".into()),
                "{read}"
            );
            assert_eq!(
                opened(HostOs::Linux, &format!("/src/{read}")),
                Ok("xdg-open".into()),
                "{read}"
            );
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
                opened(HostOs::Windows, &format!(r"C:\src\{name}")),
                Ok(PLAIN_WINDOWS.into()),
                "{name}"
            );
            assert_eq!(
                opened(HostOs::Linux, &format!("/src/{name}")),
                Ok(PLAIN_LINUX.into()),
                "{name}"
            );
        }
    }

    #[test]
    fn the_explorer_gets_a_comma_in_quotes() {
        let line = |start: Result<Start, String>| explorer_line(&start.expect("opens"));
        for path in [r"C:\s\chart,v2.png", r"C:\s\x.cmd,.png", r"\\wsl.localhost\A\a b,c.pdf"] {
            let picture = open(HostOs::Windows, "native", path, None, None, None);
            assert_eq!(line(picture), Some(Ok(format!("\"{path}\""))));
        }
        let folder = reveal_plan::reveal(HostOs::Windows, "native", r"C:\a,b", None);
        assert_eq!(line(folder), Some(Ok(r#""C:\a,b""#.to_owned())));
        assert!(explorer_line(&Start::new("explorer.exe", "a\" b")).is_some_and(|line| line.is_err()));
        assert_eq!(explorer_line(&Start::new("notepad.exe", "a,b")), None);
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
            assert!(open(host, "native", path, None, None, None).is_err(), "{path}");
        }
        assert!(open(HostOs::Windows, "wsl:Arch", "/home/n/x.exe", None, None, None).is_err());
        assert!(
            open(HostOs::Windows, "ssh:build", "/src/a.ts", None, None, None).is_err(),
            "nothing of a server"
        );
    }

    /// With an editor every text goes to it, a script too, by the path this computer has for it; what it cannot show does not.
    #[test]
    fn the_editor_gets_the_texts() {
        let here = Here {
            host: HostOs::Windows,
            var: &|_| None,
            runs: &|_| true,
        };
        let code = find(r"C:\x\Code.exe", &here).expect("usable").expect("there");
        let open = |env: &str, path: &str| open(HostOs::Windows, env, path, None, Some(&code), Some(4));
        for name in ["a.ts", "a.ps1", "Makefile", "a.html"] {
            let start = open("wsl:Arch", &format!("/home/n/{name}")).expect(name);
            assert_eq!(start.program, r"C:\x\Code.exe", "{name}");
            assert_eq!(start.args, ["-g", &format!(r"\\wsl.localhost\Arch\home\n\{name}:4")]);
        }
        assert_eq!(
            open("native", r"C:\s\a.png"),
            Ok(Start::new("explorer.exe", r"C:\s\a.png"))
        );
        assert!(open("native", r"C:\s\a.exe").is_err());
        assert!(open("ssh:build", "/s/a.ts").is_err());
        assert!(for_editor("a.ps1") && !for_editor("a.png") && !for_editor("a.exe"));
    }
}
