//! Which editor files open in and what it is told.

use super::*;

const LOCAL_DIR: &str = r"C:\Users\n\AppData\Local";
const CODE: &str = r"C:\Users\n\AppData\Local\Programs\Microsoft VS Code\Code.exe";

/// The editor of `setting` on a computer with these variables and programs.
fn on(host: HostOs, setting: &str, vars: &[(&str, &str)], programs: &[&str]) -> Result<Option<Editor>, String> {
    let var = |name: &str| {
        let var = vars.iter().find(|(var, _)| *var == name);
        var.map(|(_, value)| (*value).to_owned())
    };
    find(
        setting,
        &Here {
            host,
            var: &var,
            runs: &|path| programs.contains(&path),
        },
    )
}

fn windows(setting: &str, path: &str, programs: &[&str]) -> Result<Option<Editor>, String> {
    let vars = [("PATH", path), (LOCAL, LOCAL_DIR), (ALL_USERS, r"C:\Program Files")];
    on(HostOs::Windows, setting, &vars, programs)
}

fn linux(setting: &str, vars: &[(&str, &str)], programs: &[&str]) -> Result<Option<Editor>, String> {
    let vars = [&[("PATH", "/home/n/.local/bin:/usr/bin")], vars].concat();
    on(HostOs::Linux, setting, &vars, programs)
}

fn found(editor: Result<Option<Editor>, String>) -> (String, String) {
    let editor = editor.expect("usable").expect("one is there");
    (editor.name, editor.program)
}

fn pair(name: &str, program: &str) -> (String, String) {
    (name.to_owned(), program.to_owned())
}

#[test]
fn automatic_takes_the_first_of_the_list_that_is_installed() {
    let sublime = r"C:\Program Files\Sublime Text\sublime_text.exe";
    let zed = r"C:\Users\n\AppData\Local\Programs\Zed\bin\zed.exe";
    assert_eq!(found(windows("", "", &[sublime, zed, CODE])), pair("VS Code", CODE));
    assert_eq!(found(windows(" ", "", &[sublime, zed])), pair("Zed", zed));
    assert_eq!(found(windows("", "", &[sublime])), pair("Sublime Text", sublime));
    assert_eq!(windows("", r"C:\Windows", &[r"C:\Windows\notepad.exe"]), Ok(None));
    assert_eq!(
        found(linux("", &[], &["/usr/bin/zeditor", "/usr/bin/cursor"])),
        pair("Cursor", "/usr/bin/cursor")
    );
}

/// Where each installer puts its editor, with nothing of it on `PATH`.
#[test]
fn an_editor_is_found_where_its_installer_puts_it() {
    for (name, path) in [
        ("VS Code", "/snap/bin/code"),
        ("Sublime Text", "/opt/sublime_text/sublime_text"),
    ] {
        assert_eq!(found(linux("", &[], &[path])), pair(name, path));
    }
    for path in [
        r"C:\Users\n\AppData\Local\Programs\cursor\Cursor.exe",
        r"C:\Program Files\cursor\Cursor.exe",
    ] {
        assert_eq!(found(windows("", "", &[path])), pair("Cursor", path));
    }
}

/// `code` is a batch file on Windows, which would read a file's name as commands.
#[test]
fn a_batch_file_is_never_started() {
    let dir = r"D:\VS Code\bin";
    let code = [r"D:\VS Code\bin\code.cmd", r"D:\VS Code\Code.exe"];
    for setting in [
        "",
        "code",
        "code.cmd",
        r"'D:\VS Code\bin\code.cmd'",
        r"'D:\VS Code\bin\code'",
    ] {
        assert_eq!(
            found(windows(setting, dir, &code)),
            pair("VS Code", code[1]),
            "{setting}"
        );
    }
    let cursor = [r"D:\cursor\resources\app\bin\cursor.cmd", r"D:\cursor\Cursor.exe"];
    assert_eq!(
        found(windows("cursor", r"D:\cursor\resources\app\bin", &cursor)),
        pair("Cursor", cursor[1])
    );
    for (setting, name, exe) in [
        ("code-insiders", "VS Code Insiders", "Code - Insiders.exe"),
        ("codium", "VSCodium", "VSCodium.exe"),
        ("windsurf", "Windsurf", "Windsurf.exe"),
    ] {
        let there = [format!(r"D:\e\bin\{setting}.cmd"), format!(r"D:\e\{exe}")];
        let editor = windows(setting, r"D:\e\bin", &[&there[0], &there[1]]);
        assert_eq!(found(editor), pair(name, &there[1]));
    }
    let own = windows("mine", r"D:\b", &[r"D:\b\mine.cmd"]).expect_err("no program behind it");
    assert!(own.starts_with("mine.cmd is a batch file"), "{own}");
    assert_eq!(windows("", dir, &code[..1]), Ok(None), "nor by itself");
}

#[test]
fn nothing_comes_from_the_folder_the_app_runs_in() {
    let here = ["code", "./code", "bin/code", r".\code.exe", r"\code.exe", "/code"];
    assert_eq!(on(HostOs::Linux, "", &[("PATH", ":.:bin::")], &here), Ok(None));
    let vars = [("PATH", r".;;bin;\;\\host\share"), (LOCAL, "")];
    let share = [here.as_slice(), &[r"\\host\share\code.exe"]].concat();
    assert_eq!(on(HostOs::Windows, "", &vars, &share), Ok(None));
    for setting in [
        "./code",
        "bin/code",
        r"bin\code.exe",
        r"\code.exe",
        r"..\code",
        "''",
        "'code",
    ] {
        assert!(words(setting).is_err(), "{setting}");
    }
}

/// The `zed` of the system's tools is a service of a file system.
#[test]
fn a_service_is_no_editor() {
    let vars = [("PATH", "/usr/sbin:/sbin/:/usr/bin")];
    assert_eq!(on(HostOs::Linux, "", &vars, &["/usr/sbin/zed", "/sbin//zed"]), Ok(None));
    let arch = |programs: &[&str]| linux("", &[], programs);
    assert_eq!(arch(&["/usr/bin/zed", "/usr/bin/zpool"]), Ok(None));
    let both = ["/usr/bin/zed", "/usr/bin/zpool", "/usr/bin/zeditor"];
    assert_eq!(found(arch(&both)), pair("Zed", "/usr/bin/zeditor"));
    assert_eq!(found(arch(&["/usr/bin/zed"])).0, "Zed");
}

#[test]
fn the_linux_variables_count_when_they_name_a_window() {
    let programs = ["/usr/bin/vim", "/usr/bin/code", "/usr/bin/kate", "/usr/bin/subl"];
    for (vars, name) in [
        (&[("VISUAL", "subl -w"), ("EDITOR", "vim")][..], "Sublime Text"),
        (&[("VISUAL", "vim"), ("EDITOR", "kate")], "Kate"),
        (&[("EDITOR", "vim")], "VS Code"),
        (&[("VISUAL", "gedit")], "VS Code"),
        (&[], "VS Code"),
    ] {
        assert_eq!(found(linux("", vars, &programs)).0, name, "{vars:?}");
    }
    let subl = linux("", &[("VISUAL", "subl -w")], &programs).unwrap().unwrap();
    assert_eq!(subl.start("/a", None).args, ["-w", "/a"]);
}

#[test]
fn a_named_program_is_used_or_missing() {
    assert_eq!(
        linux("nope -x", &[], &[]),
        Err("The editor nope was not found".to_owned())
    );
    assert_eq!(linux("/opt/x/ed", &[], &["/opt/x/ed"]).unwrap().unwrap().name, "ed");
    // Its installer may leave it off `PATH`.
    assert_eq!(found(windows("code", "", &[CODE])), pair("VS Code", CODE));
}

#[test]
fn every_editor_is_told_the_line_its_way() {
    let path = "/s/a b.ts";
    for (setting, args) in [
        ("code", &["-g", "/s/a b.ts:7"][..]),
        ("code --reuse-window", &["--reuse-window", "-g", "/s/a b.ts:7"]),
        ("zed", &["/s/a b.ts:7"]),
        ("subl", &["/s/a b.ts:7"]),
        ("rustrover", &["--line", "7", "/s/a b.ts"]),
        ("gvim", &["+7", "/s/a b.ts"]),
        ("notepad++", &["-n7", "/s/a b.ts"]),
        ("mine", &["/s/a b.ts"]),
        ("mine -x", &["-x", "/s/a b.ts"]),
        ("mine --at={line}", &["--at=7", "/s/a b.ts"]),
        ("code --goto {path}:{line}:1", &["--goto", "/s/a b.ts:7:1"]),
        ("mine '{path} {x}{' {line}", &["/s/a b.ts {x}{", "7"]),
    ] {
        let program = format!("/usr/bin/{}", setting.split(' ').next().unwrap());
        let editor = linux(setting, &[], &[&program]).unwrap().unwrap();
        let start = editor.start(path, Some(7));
        assert_eq!(
            (start.program, start.args.as_slice()),
            (program, &args.map_owned()[..]),
            "{setting}"
        );
    }
    let mine = linux("mine {path} +{line}", &[], &["/usr/bin/mine"]).unwrap().unwrap();
    assert_eq!(mine.start(path, None).args, [path, "+1"], "no line is the first");
}

trait Owned {
    fn map_owned(&self) -> Vec<String>;
}

impl Owned for &[&str] {
    fn map_owned(&self) -> Vec<String> {
        self.iter().map(|arg| (*arg).to_owned()).collect()
    }
}

#[test]
fn an_editor_of_the_worktree_is_known_for_one() {
    let bin = "/home/n/src/x/node_modules/.bin";
    let code = format!("{bin}/code");
    let editor = on(HostOs::Linux, "", &[("PATH", bin)], &[&code]).unwrap().unwrap();
    assert!(editor.automatic && editor.is_in("/home/n/src/x") && editor.is_in("/home/n/src/x/"));
    assert!(!editor.is_in("/home/n/src/X") && !editor.is_in("/home/n/s"));
    let editor = windows("", "", &[CODE]).unwrap().unwrap();
    assert!(editor.is_in(r"c:\users\N") && !editor.is_in(r"c:\user"));
}

/// Every name reaches the editor whole and as one argument.
#[test]
fn odd_names_stay_what_they_are() {
    let code = linux("code", &[], &["/usr/bin/code"]).unwrap().unwrap();
    let mine = linux("mine --f={path} {line}", &[], &["/usr/bin/mine"])
        .unwrap()
        .unwrap();
    for path in [
        "/s/-rf",
        "/s/a \"b\" 'c'.ts",
        "/s/{path}",
        "/s/{line}{path}",
        "/s/$(id) & calc | x;`y`.ts",
        "/s/%PATH%^!.ts",
        "/s/ä\n.ts",
    ] {
        assert_eq!(code.start(path, Some(3)).args, ["-g", &format!("{path}:3")], "{path:?}");
        assert_eq!(
            mine.start(path, Some(3)).args,
            [&format!("--f={path}"), "3"],
            "{path:?}"
        );
    }
    // An editor would take the number for a line of another file.
    assert_eq!(code.start("/s/a:12", Some(3)).args, ["/s/a:12"]);
    assert_eq!(code.start("/é/a:12", Some(3)).args, ["/é/a:12"]);
    assert_eq!(code.start("/s/a:12/b.ts", Some(3)).args, ["/s/a:12/b.ts"]);
    assert_eq!(code.start(r"C:\s\a.ts", Some(3)).args, ["-g", r"C:\s\a.ts:3"]);
}
