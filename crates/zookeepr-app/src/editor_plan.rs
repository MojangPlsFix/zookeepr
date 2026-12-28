//! The editor files open in (`[files] editor`): the program the user named, or the first of a short list that is installed,
//! and how it is told a file and a line. Pure: [`Here`] says what this computer has.
//!
//! No shell reads any of it, and a program is only taken from its known place, a whole path or a whole folder of `PATH`,
//! never from the folder the app happens to run in.

use crate::vm::config::programs::split;
use crate::vm::remove::HostOs;

/// A program to start with its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub program: String,
    pub args: Vec<String>,
}

impl Start {
    pub fn new(program: impl Into<String>, arg: impl Into<String>) -> Start {
        Start {
            program: program.into(),
            args: vec![arg.into()],
        }
    }
}

/// How an editor takes a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// `-g path:line`
    Goto,
    /// `path:line`
    Suffix,
    /// `--line 5 path`
    Option,
    /// `+5 path`, `-n5 path`
    Before(&'static str),
}

struct Known {
    name: &'static str,
    /// What its program is called, without an ending and in small letters.
    stems: &'static [&'static str],
    /// The program behind the batch file that Windows finds on `PATH`.
    behind: Option<&'static str>,
    form: Form,
    /// Where its installer puts it on Windows: a variable and the path below it.
    windows: &'static [(&'static str, &'static str)],
    linux: &'static [&'static str],
}

const LOCAL: &str = "LOCALAPPDATA";
const ALL_USERS: &str = "ProgramFiles";

const fn known(name: &'static str, stems: &'static [&'static str], form: Form) -> Known {
    Known {
        name,
        stems,
        behind: None,
        form,
        windows: &[],
        linux: &[],
    }
}

/// What automatic looks for, in this order.
const LISTED: [Known; 4] = [
    Known {
        behind: Some("Code.exe"),
        windows: &[
            (LOCAL, r"Programs\Microsoft VS Code\Code.exe"),
            (ALL_USERS, r"Microsoft VS Code\Code.exe"),
        ],
        linux: &["/usr/bin/code", "/snap/bin/code"],
        ..known("VS Code", &["code"], Form::Goto)
    },
    Known {
        behind: Some("Cursor.exe"),
        windows: &[
            (LOCAL, r"Programs\cursor\Cursor.exe"),
            (ALL_USERS, r"cursor\Cursor.exe"),
        ],
        ..known("Cursor", &["cursor"], Form::Goto)
    },
    Known {
        windows: &[(LOCAL, r"Programs\Zed\bin\zed.exe"), (ALL_USERS, r"Zed\bin\zed.exe")],
        ..known("Zed", &["zeditor", "zed"], Form::Suffix)
    },
    Known {
        windows: &[(ALL_USERS, r"Sublime Text\sublime_text.exe")],
        linux: &["/opt/sublime_text/sublime_text"],
        ..known("Sublime Text", &["subl", "sublime_text"], Form::Suffix)
    },
];

/// More that open a window and take a line, for a user who names one.
const OTHERS: [Known; 15] = [
    Known {
        behind: Some("Code - Insiders.exe"),
        ..known("VS Code Insiders", &["code-insiders", "code - insiders"], Form::Goto)
    },
    Known {
        behind: Some("VSCodium.exe"),
        ..known("VSCodium", &["codium", "vscodium"], Form::Goto)
    },
    Known {
        behind: Some("Windsurf.exe"),
        ..known("Windsurf", &["windsurf"], Form::Goto)
    },
    known("IntelliJ IDEA", &["idea", "idea64"], Form::Option),
    known("PyCharm", &["pycharm", "pycharm64"], Form::Option),
    known("WebStorm", &["webstorm", "webstorm64"], Form::Option),
    known("RustRover", &["rustrover", "rustrover64"], Form::Option),
    known("GoLand", &["goland", "goland64"], Form::Option),
    known("CLion", &["clion", "clion64"], Form::Option),
    known("Kate", &["kate"], Form::Option),
    known("gVim", &["gvim"], Form::Before("+")),
    known("gedit", &["gedit"], Form::Before("+")),
    known("Text Editor", &["gnome-text-editor"], Form::Before("+")),
    known("Mousepad", &["mousepad"], Form::Option),
    known("Notepad++", &["notepad++"], Form::Before("-n")),
];

/// What stands for the file and the line in the arguments the user wrote.
const PATH: &str = "{path}";
const LINE: &str = "{line}";
const BATCH: [&str; 2] = [".cmd", ".bat"];

/// What this computer has.
pub struct Here<'a> {
    pub host: HostOs,
    /// A variable of the app's environment.
    pub var: &'a dyn Fn(&str) -> Option<String>,
    /// Whether a program can be started at a path.
    pub runs: &'a dyn Fn(&str) -> bool,
}

/// An editor that is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    /// What the user calls it.
    pub name: String,
    /// Found rather than named by the user.
    pub automatic: bool,
    pub program: String,
    args: Vec<String>,
    form: Option<Form>,
}

/// The editor of the setting `text`, or with none the one automatic finds, if any. The error says why the program that was
/// named cannot be used.
pub fn find(text: &str, here: &Here<'_>) -> Result<Option<Editor>, String> {
    if text.trim().is_empty() {
        return Ok(automatic(here));
    }
    let mut words = words(text)?;
    let program = words.remove(0);
    let path = here.program(&program)?;
    Ok(Some(Editor::new(&path, words, false)))
}

/// `text` as a program and its arguments, or what is wrong with it, in words that follow the key's name.
pub fn words(text: &str) -> Result<Vec<String>, &'static str> {
    let words = split(text).ok_or("has a quote that is not closed")?;
    let Some(program) = words.first().filter(|program| !program.is_empty()) else {
        return Err("names no program");
    };
    let folder = program.contains(['/', '\\']) && !program.starts_with('/') && !on_a_drive(program);
    if folder {
        return Err("must be the name of a program or its whole path");
    }
    Ok(words)
}

/// `C:\…` or `C:/…`.
fn on_a_drive(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

fn automatic(here: &Here<'_>) -> Option<Editor> {
    let own = match here.host {
        HostOs::Windows => None,
        // One that runs in a terminal has no window to open.
        HostOs::Linux => ["VISUAL", "EDITOR"].iter().find_map(|name| {
            let mut words = words(&(here.var)(name)?).ok()?;
            let program = words.remove(0);
            known_as(&program)?;
            Some(Editor::new(&here.program(&program).ok()?, words, true))
        }),
    };
    own.or_else(|| {
        let path = LISTED.iter().find_map(|known| here.installed(known))?;
        Some(Editor::new(&path, Vec::new(), true))
    })
}

/// The last part of a path of either system.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn stem(path: &str) -> String {
    let name = file_name(path).to_ascii_lowercase();
    let end = [".exe", ".cmd", ".bat"].iter().find_map(|end| name.strip_suffix(end));
    end.map(str::to_owned).unwrap_or(name)
}

fn known_as(program: &str) -> Option<&'static Known> {
    let stem = stem(program);
    LISTED
        .iter()
        .chain(&OTHERS)
        .find(|known| known.stems.contains(&stem.as_str()))
}

impl Here<'_> {
    /// The whole folders of `PATH`. A part that depends on where the app runs is left out; so are, on Linux, the folders of
    /// the system's own tools, where `zed` is a service of a file system.
    fn folders(&self) -> Vec<String> {
        let path = (self.var)("PATH").unwrap_or_default();
        let (between, whole): (char, fn(&str) -> bool) = match self.host {
            HostOs::Windows => (';', on_a_drive),
            HostOs::Linux => (':', |dir| {
                dir.starts_with('/') && !dir.trim_end_matches('/').ends_with("/sbin")
            }),
        };
        let folders = path.split(between).map(|dir| dir.trim().trim_matches('"'));
        folders.filter(|dir| whole(dir)).map(str::to_owned).collect()
    }

    fn installed(&self, known: &Known) -> Option<String> {
        let place = match self.host {
            HostOs::Windows => known.windows.iter().find_map(|(var, below)| {
                let base = (self.var)(var).filter(|base| on_a_drive(base))?;
                let path = format!(r"{}\{below}", base.trim_end_matches('\\'));
                (self.runs)(&path).then_some(path)
            }),
            HostOs::Linux => known
                .linux
                .iter()
                .find(|path| (self.runs)(path))
                .map(|path| (*path).to_owned()),
        };
        place.or_else(|| known.stems.iter().find_map(|stem| self.on_path(stem)?.ok()))
    }

    /// The program `name` of a folder of `PATH`; an error for a batch file that hides none.
    fn on_path(&self, name: &str) -> Option<Result<String, String>> {
        let windows = self.host == HostOs::Windows;
        let at = |dir: &String| {
            let dir = dir.trim_end_matches(['/', '\\']);
            if windows {
                return self.at(&format!(r"{dir}\{name}"));
            }
            // The `zed` beside `zpool` is the service of a file system, also where `sbin` is the same folder.
            if name == "zed" && (self.runs)(&format!("{dir}/zpool")) {
                return None;
            }
            let path = format!("{dir}/{name}");
            (self.runs)(&path).then_some(Ok(path))
        };
        self.folders().iter().find_map(at)
    }

    /// The program at the Windows path `path`, which may lack its ending.
    fn at(&self, path: &str) -> Option<Result<String, String>> {
        let low = path.to_ascii_lowercase();
        if BATCH.iter().any(|end| low.ends_with(end)) {
            return (self.runs)(path).then(|| self.behind(path));
        }
        if low.ends_with(".exe") {
            return (self.runs)(path).then(|| Ok(path.to_owned()));
        }
        let exe = format!("{path}.exe");
        if (self.runs)(&exe) {
            return Some(Ok(exe));
        }
        let batch = BATCH
            .iter()
            .map(|end| format!("{path}{end}"))
            .find(|path| (self.runs)(path))?;
        Some(self.behind(&batch))
    }

    /// The program that the batch file `path` starts. Windows reads the arguments of a batch file as commands, so a file's
    /// name could be one.
    fn behind(&self, path: &str) -> Result<String, String> {
        let exe = known_as(path).and_then(|known| known.behind);
        let found = exe.and_then(|exe| {
            let mut folder = path;
            (0..4).find_map(|_| {
                folder = folder.rsplit_once(['\\', '/'])?.0;
                let path = format!(r"{folder}\{exe}");
                (self.runs)(&path).then_some(path)
            })
        });
        found.ok_or_else(|| {
            format!(
                "{} is a batch file, which cannot be given a file safely. Name its .exe",
                file_name(path)
            )
        })
    }

    /// The program the user calls `name`, by its name or whole path.
    fn program(&self, name: &str) -> Result<String, String> {
        let path = name.contains(['/', '\\']);
        let found = match self.host {
            _ if !path => self.on_path(name),
            HostOs::Windows => self.at(name),
            HostOs::Linux => (self.runs)(name).then(|| Ok(name.to_owned())),
        };
        found.unwrap_or_else(|| {
            // Its installer may have left it off `PATH`.
            let place = known_as(name).filter(|_| !path).and_then(|known| self.installed(known));
            place.ok_or_else(|| format!("The editor {name} was not found"))
        })
    }
}

impl Editor {
    fn new(path: &str, args: Vec<String>, automatic: bool) -> Editor {
        let known = known_as(path);
        Editor {
            name: known.map_or_else(|| stem(path), |known| known.name.to_owned()),
            automatic,
            program: path.to_owned(),
            args,
            form: known.map(|known| known.form),
        }
    }

    /// Whether its program lies in `folder`, on Windows in any case of the letters.
    pub fn is_in(&self, folder: &str) -> bool {
        let same = |path: &str| {
            let path = path.replace('\\', "/");
            if on_a_drive(&self.program) {
                path.to_lowercase()
            } else {
                path
            }
        };
        let folder = same(folder);
        same(&self.program).starts_with(&format!("{}/", folder.trim_end_matches('/')))
    }

    /// The editor on the file at the whole path `path`, at `line` where one is known.
    pub fn start(&self, path: &str, line: Option<u32>) -> Start {
        let own = |mark: &str| self.args.iter().any(|arg| arg.contains(mark));
        let mut args: Vec<String> = self.args.iter().map(|arg| filled(arg, path, line)).collect();
        if !own(PATH) {
            // An editor reads numbers behind a colon as a line, those of a name too.
            let rest = if on_a_drive(path) { &path[2..] } else { path };
            let colon = rest.contains(':');
            match (self.form, line.filter(|_| !own(LINE))) {
                (Some(Form::Goto), Some(line)) if !colon => {
                    args.extend(["-g".to_owned(), format!("{path}:{line}")]);
                }
                (Some(Form::Suffix), Some(line)) if !colon => args.push(format!("{path}:{line}")),
                (Some(Form::Option), Some(line)) => {
                    args.extend(["--line".to_owned(), line.to_string(), path.to_owned()]);
                }
                (Some(Form::Before(sign)), Some(line)) => args.extend([format!("{sign}{line}"), path.to_owned()]),
                _ => args.push(path.to_owned()),
            }
        }
        Start {
            program: self.program.clone(),
            args,
        }
    }
}

/// `arg` with the file and the line in it, in one pass: a file may itself be called `{line}`.
fn filled(arg: &str, path: &str, line: Option<u32>) -> String {
    let line = line.unwrap_or(1).to_string();
    let (mut out, mut rest) = (String::new(), arg);
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let mark = [(PATH, path), (LINE, &line)]
            .into_iter()
            .find_map(|(mark, value)| Some((rest.strip_prefix(mark)?, value)));
        let (after, value) = mark.unwrap_or((&rest[1..], "{"));
        out.push_str(value);
        rest = after;
    }
    out + rest
}

#[cfg(test)]
#[path = "editor_plan_tests.rs"]
mod tests;
