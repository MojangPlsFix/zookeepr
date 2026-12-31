//! Paste, image paste, copied files and drops (decisions; `ui/terminal_view.rs` reads the clipboard and sends):
//! what a paste chord pastes, how pasted text is made safe, how paths are quoted for what reads them (the
//! terminal's shell, or the input box of the harness in front) and translated into a WSL distro, and which route a
//! clipboard image takes for the program in the tab.
//!
//! Merged from Windows Terminal (`TrimPaste`, `FilterStringForPaste`), Herdr (herdr-app src/terminal.rs `paste`,
//! src/terminal/drag_paths.rs `quote_paths`/`validate_paths`, Apache-2.0) and Orca (`sanitizeBracketedPasteText`,
//! the image-path rule of `terminal-drop-path-writer.ts`); see DECISIONS "Paste, image paste and drops".

use zookeepr_proto::model::EnvId;

use crate::raster;
use crate::vm::close::{Action, Dialog};
use crate::vm::tabs::Harness;
use crate::vm::wsl_id::DEFAULT_AUTOMOUNT_ROOT;

/// What ESC becomes in pasted text: the visible SYMBOL FOR ESCAPE (Orca), so no pasted sequence (a nested
/// `ESC[20ESC[201~1~` included) can end the bracketed paste early or drive the terminal.
pub const ESC_SHOWN: char = '\u{241B}';

/// The name an image paste suggests for its file; the daemon makes it unique in the terminal's files dir.
pub const IMAGE_NAME: &str = "image.png";

/// How a terminal's shell reads a quoted path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    /// sh, bash, zsh, fish and every program in a Unix terminal: `'…'` with `'` as `'\''`.
    Posix,
    /// PowerShell: `'…'` with every single quote doubled, the typographic ones too (never `"…"`, which expands `$`,
    /// `$( )` and backticks).
    PowerShell,
    /// cmd.exe: `"…"`; a path holding a character cmd changes even there (`%`, `!`, `^`, `"`) is refused.
    Cmd,
}

/// The WSL distro a terminal runs in, and where it mounts the Windows drives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WslTarget {
    pub distro: String,
    pub automount_root: String,
}

/// What a paste into one terminal needs to know about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasteTarget {
    pub shell: ShellKind,
    /// Set for a terminal in a WSL distro: the app's Windows paths are translated into it.
    pub wsl: Option<WslTarget>,
    /// The name of the server a terminal runs on, which has none of this computer's files and addresses.
    pub server: Option<String>,
    /// The harness in front ([`crate::vm::status::harness_of`]): its input box takes paths its own way.
    pub harness: Option<Harness>,
    /// The terminal's core takes `terminal.put_file`.
    pub takes_files: bool,
    /// Its shell marks its commands: one was heard of.
    pub marks: bool,
}

impl PasteTarget {
    /// The target of a terminal in environment `env` whose core reports default shell
    /// `shell` and, for a distro, `automount_root` (default `/mnt/`). `on_windows`: that core runs on
    /// Windows, so its shell is PowerShell or cmd.
    pub fn new(
        env: &str,
        shell: &str,
        on_windows: bool,
        automount_root: Option<&str>,
        harness: Option<Harness>,
        takes_files: bool,
    ) -> PasteTarget {
        let mut server = None;
        let (shell, wsl) = match env.parse() {
            Ok(EnvId::Wsl(distro)) => {
                let automount_root = automount_root.unwrap_or(DEFAULT_AUTOMOUNT_ROOT).to_owned();
                (ShellKind::Posix, Some(WslTarget { distro, automount_root }))
            }
            Ok(EnvId::Ssh(key)) => {
                server = Some(key.to_string());
                (shell_kind(shell, on_windows), None)
            }
            Ok(EnvId::Native) | Err(_) => (shell_kind(shell, on_windows), None),
        };
        PasteTarget {
            shell,
            wsl,
            server,
            harness,
            takes_files,
            marks: false,
        }
    }
}

/// The quoting of a terminal whose shell is `shell`: on Windows PowerShell (the default shell) where it is no other one.
fn shell_kind(shell: &str, on_windows: bool) -> ShellKind {
    let kind = if on_windows {
        windows_shell(shell)
    } else {
        Some(ShellKind::Posix)
    };
    kind.unwrap_or(ShellKind::PowerShell)
}

/// The quoting of the program `file` on Windows where it is a shell: cmd, a Unix one (Git Bash, MSYS2) or PowerShell.
fn windows_shell(file: &str) -> Option<ShellKind> {
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file).to_ascii_lowercase();
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "cmd" => Some(ShellKind::Cmd),
        "sh" | "bash" | "zsh" | "fish" => Some(ShellKind::Posix),
        "pwsh" | "powershell" => Some(ShellKind::PowerShell),
        _ => None,
    }
}

/// The shell that reads what is typed into a tab whose own program is `file`: that program where it is one, else what the
/// program would start, the environment's `shell`.
pub fn reader<'a>(file: Option<&'a str>, shell: &'a str) -> &'a str {
    file.filter(|file| windows_shell(file).is_some()).unwrap_or(shell)
}

/// What a paste chord does with the clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clip {
    /// Its text, as a text paste.
    Text(String),
    /// Copied files (Explorer `Ctrl+C`, `CF_HDROP`), pasted like a drop of them.
    Files,
    /// An image and nothing else: [`image_route`] decides.
    Image,
    /// Nothing pasteable: the chord goes to the program as its own key.
    Nothing,
}

/// What a paste chord pastes from a clipboard of text entries `texts`, copied files (`files`) and an image (`image`):
/// the text, else the files, else the image (DECISIONS 2026-12-18 and 2026-12-19).
pub fn clip<'a>(texts: impl IntoIterator<Item = &'a str>, files: bool, image: bool) -> Clip {
    let text: String = texts.into_iter().collect();
    if !text.is_empty() {
        Clip::Text(text)
    } else if files {
        Clip::Files
    } else if image {
        Clip::Image
    } else {
        Clip::Nothing
    }
}

/// Where a clipboard image goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageRoute {
    /// Put on the terminal's machine (`terminal.put_file`), its path pasted.
    PastePath,
    /// The paste chord goes to the program as its own key (`Ctrl+V` as `^V`), which reads the clipboard itself.
    ForwardKey,
}

/// The route of a clipboard image in a terminal whose core does or does not take files. Every harness takes a
/// pasted image path (DECISIONS "Image paste per harness"; each harness's file in the core's `agent/harness/` has
/// how and its source), and so does any other program, so whatever is in front (`_harness`) the path is the route
/// wherever the core can hold the file. An older core leaves the image to the program's own clipboard key.
pub fn image_route(_harness: Option<Harness>, takes_files: bool) -> ImageRoute {
    if takes_files {
        ImageRoute::PastePath
    } else {
        ImageRoute::ForwardKey
    }
}

/// How a paste is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteKind {
    /// Clipboard text: sanitized and trimmed ([`sanitize_text`]).
    Text,
    /// Paths built here (already safe): sent as they are, in bracketed-paste markers when the program enabled them.
    Paths,
}

/// Clipboard text made safe to paste: ESC becomes [`ESC_SHOWN`], every other control character but Tab and the
/// line breaks is dropped, and CRLF becomes LF. Unbracketed, text whose only line break is trailing whitespace is
/// trimmed (Windows Terminal's `TrimPaste`: a copied line never runs by itself) and LF becomes CR; a multi-line
/// paste keeps its breaks for the safety check, which asks before sending it.
pub fn sanitize_text(text: &str, bracketed: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\x1b' => out.push(ESC_SHOWN),
            '\t' | '\n' | '\r' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    if bracketed {
        return out;
    }
    let body = out.trim_end();
    if !body.contains(['\n', '\r']) {
        out.truncate(body.len());
    }
    out.replace('\n', "\r")
}

/// What he reads where [`confirm_dialog`] would open over something else.
pub const NOT_ASKED: &str = "The lines you pasted into another tab were not sent. Paste them there again.";

/// The confirmation of a paste the safety check refused (line breaks into a program without bracketed paste,
/// which would run each line as it arrives): Windows Terminal's multi-line warning, sent as is once confirmed.
pub fn confirm_dialog(terminal: &str, text: String) -> Dialog {
    let lines = text.split(['\r', '\n']).filter(|line| !line.is_empty()).count().max(2);
    Dialog {
        title: format!("Paste {lines} lines?"),
        body: "This program does not mark pasted text, so each line break runs like Enter.".to_owned(),
        confirm: "Paste".to_owned(),
        action: Action::Paste {
            terminal: terminal.to_owned(),
            text,
        },
        alternate: None,
        decline: None,
        option: None,
    }
}

/// A path the paste refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A control character (a newline would be Enter in an unbracketed paste, even inside quotes).
    Control,
    /// A WSL UNC path of another distro than the terminal's.
    OtherDistro { distro: String, target: String },
    /// A path the terminal's distro cannot reach (a network share, a relative path).
    Unreachable { path: String, target: String },
    /// A path cmd cannot be given literally: it expands `%VAR%` and `!VAR!` even inside double quotes, where it has
    /// no escape.
    Cmd { path: String },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Control => f.write_str("Cannot paste a path that holds a control character."),
            Refusal::OtherDistro { distro, target } => {
                write!(f, "Cannot paste a file from {distro} into a terminal in {target}.")
            }
            Refusal::Unreachable { path, target } => write!(f, "Cannot paste {path}: {target} cannot reach it."),
            Refusal::Cmd { path } => write!(f, "Cannot paste {path} into cmd: it would change its % ! ^ or \"."),
        }
    }
}

/// Characters a POSIX shell (and Codex's shlex) takes literally outside quotes. `~` and `=` only after the first
/// character (tilde and zsh `=cmd` expansion).
fn posix_safe(c: char, first: bool) -> bool {
    c.is_alphanumeric()
        || matches!(c, '/' | '.' | '_' | '-' | '+' | ':' | '@' | '%' | ',')
        || (!first && matches!(c, '~' | '='))
}

/// Characters PowerShell and cmd take literally in an argument.
fn windows_safe(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\\' | '/' | '.' | '_' | '-' | ':')
}

fn all_safe(path: &str, safe: impl Fn(char, bool) -> bool) -> bool {
    !path.is_empty() && path.chars().enumerate().all(|(i, c)| safe(c, i == 0))
}

/// Characters cmd changes even inside double quotes, where it has no escape: `%VAR%`, `!VAR!` (delayed expansion,
/// which also eats `^`) and the quote itself.
fn cmd_unquotable(c: char) -> bool {
    matches!(c, '%' | '!' | '^' | '"')
}

/// Characters a double-quoted string expands or ends at in PowerShell (`$`, the backtick escape, the typographic
/// double quotes) or cmd ([`cmd_unquotable`]).
fn expands_in_double_quotes(c: char) -> bool {
    matches!(c, '$' | '`' | '\u{201c}' | '\u{201d}' | '\u{201e}') || cmd_unquotable(c)
}

/// `s` as one PowerShell single-quoted string: every single quote doubled, the typographic ones too, since
/// PowerShell also ends a single-quoted string at ‘ ’ ‚ ‛ (the core's `agent::relaunch::pwsh_word`).
fn pwsh_word(s: &str) -> String {
    let mut quoted = String::with_capacity(s.len() + 2);
    quoted.push('\'');
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

/// `path` as one literal argument for `shell`: bare when every character is literal there, else quoted
/// ([`ShellKind`]); refused for cmd when it holds a character cmd changes even in quotes.
pub fn quote_path(path: &str, shell: ShellKind) -> Result<String, Refusal> {
    Ok(match shell {
        ShellKind::Posix if all_safe(path, posix_safe) => path.to_owned(),
        ShellKind::Posix => format!("'{}'", path.replace('\'', r"'\''")),
        ShellKind::PowerShell | ShellKind::Cmd if all_safe(path, |c, _| windows_safe(c)) => path.to_owned(),
        ShellKind::PowerShell => pwsh_word(path),
        ShellKind::Cmd if path.chars().any(cmd_unquotable) => {
            return Err(Refusal::Cmd { path: path.to_owned() });
        }
        ShellKind::Cmd => format!("\"{path}\""),
    })
}

/// A path as an agent's input box takes it (Orca): raw when every character is literal, else (POSIX) each other
/// character backslash-escaped, since Claude Code strips only one pair of quotes and Codex shlex-splits a spaced
/// raw path; a Windows path is double-quoted instead (backslashes are its separators). The tab's harness can be
/// stale (its reported app outlives it at the shell's prompt), so the text is also one literal argument for the
/// shell: the backslash form is a POSIX word, and a Windows path that a double-quoted string would expand takes
/// the shell's own form ([`quote_path`]).
pub fn agent_path(path: &str, shell: ShellKind) -> Result<String, Refusal> {
    match shell {
        ShellKind::Posix => {
            let mut out = String::with_capacity(path.len());
            for (i, c) in path.chars().enumerate() {
                if !posix_safe(c, i == 0) {
                    out.push('\\');
                }
                out.push(c);
            }
            Ok(out)
        }
        ShellKind::PowerShell | ShellKind::Cmd if all_safe(path, |c, _| windows_safe(c)) => Ok(path.to_owned()),
        ShellKind::PowerShell | ShellKind::Cmd if !path.chars().any(expands_in_double_quotes) => {
            Ok(format!("\"{path}\""))
        }
        ShellKind::PowerShell | ShellKind::Cmd => quote_path(path, shell),
    }
}

/// `path` for whatever reads the terminal's input: an agent's input box when a harness is in front
/// ([`agent_path`]), else the shell ([`quote_path`]). Refused when it holds a control character.
fn path_text(path: &str, target: &PasteTarget) -> Result<String, Refusal> {
    if path.chars().any(char::is_control) {
        return Err(Refusal::Control);
    }
    match target.harness {
        Some(_) => agent_path(path, target.shell),
        None => quote_path(path, target.shell),
    }
}

/// The paste of dropped or copied files, given as the terminal's machine reads them (`conn::paste_path`
/// translates them into a WSL distro): each [`path_text`], joined by spaces, with a trailing space and no Enter.
/// Refused whole when any path is.
pub fn paths_text(paths: &[String], target: &PasteTarget) -> Result<String, Refusal> {
    let mut out = String::new();
    for path in paths {
        out.push_str(&path_text(path, target)?);
        out.push(' ');
    }
    Ok(out)
}

/// The paste of the path the core wrote a clipboard image to: its [`path_text`], no trailing space.
pub fn put_path_text(path: &str, target: &PasteTarget) -> Result<String, Refusal> {
    path_text(path, target)
}

/// A clipboard image's format, as the platform labelled it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Tiff,
    /// SVG and anything else: not pasted.
    Other,
}

/// Why a clipboard image is not pasted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageError {
    /// A format that is not converted.
    Unsupported,
    /// The bytes do not decode.
    Decode(String),
    /// Larger than this many bytes once PNG.
    TooLarge(usize),
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImageError::Unsupported => f.write_str("Cannot paste this kind of image."),
            ImageError::Decode(err) => write!(f, "Cannot read the image on the clipboard: {err}"),
            ImageError::TooLarge(max) => write!(f, "Cannot paste the image: it is larger than {} MB.", max >> 20),
        }
    }
}

/// The PNG to put for a clipboard image: a PNG as it is, other bitmaps (Windows' `CF_DIB` arrives as BMP, macOS'
/// as TIFF) re-encoded, at most `max` bytes.
pub fn png_bytes(format: ImageFormat, bytes: Vec<u8>, max: usize) -> Result<Vec<u8>, ImageError> {
    let decoded = match format {
        ImageFormat::Png => None,
        ImageFormat::Jpeg => Some(image::ImageFormat::Jpeg),
        ImageFormat::Gif => Some(image::ImageFormat::Gif),
        ImageFormat::Webp => Some(image::ImageFormat::WebP),
        ImageFormat::Bmp => Some(image::ImageFormat::Bmp),
        ImageFormat::Tiff => Some(image::ImageFormat::Tiff),
        ImageFormat::Other => return Err(ImageError::Unsupported),
    };
    let png = match decoded {
        None => bytes,
        Some(format) => {
            let picture = raster::decode(&bytes, format, image::Limits::default());
            picture
                .and_then(|picture| raster::png(&picture))
                .map_err(|err| ImageError::Decode(err.to_string()))?
        }
    };
    if png.len() > max {
        return Err(ImageError::TooLarge(max));
    }
    Ok(png)
}

pub mod send;
pub mod sends;
pub mod uploads;

/// Whether the text cursor stands behind a word, not a space, once `typed` went to the program; `before`: whether it did
/// before. What a key without text does to the line is not known, so it stays as it was.
pub fn in_word(typed: &[u8], before: bool) -> bool {
    // A paste is its text, whatever its last byte: nothing in it is a key.
    if let Some(pasted) = typed.strip_prefix(b"\x1b[200~") {
        let text = pasted.strip_suffix(b"\x1b[201~").unwrap_or(pasted);
        return text.last().map_or(before, |last| *last > b' ');
    }
    // The key a protocol names by its code: `ESC [ code … u`, and ConPTY's records, `ESC [ key ; scan ; code ; … _`.
    let mut keys = typed.rsplit(|b| *b == 0x1b).next().unwrap_or_default();
    let code = match (typed, keys.split_off_last().copied()) {
        ([0x1b, b'[', ..], Some(b'u')) => Some(0),
        ([0x1b, b'[', ..], Some(b'_')) => Some(2),
        _ => None,
    };
    if let Some(at) = code {
        let code = keys.strip_prefix(b"[").unwrap_or(keys);
        let code = code.split(|b| matches!(b, b';' | b':')).nth(at).unwrap_or_default();
        return match std::str::from_utf8(code).ok().and_then(|code| code.parse::<u32>().ok()) {
            Some(0 | 8 | 127 | 57_344..) | None => before,
            Some(code) => code > 32,
        };
    }
    match typed {
        [0x1b, b'\r'] => false,
        [0x1b, ..] => before,
        [.., 0x7f | 0x08] | [] => before,
        [.., last] => *last > b' ',
    }
}

#[cfg(test)]
mod tests;
