//! The settings page's change of one key through the loader (AC-CONFIG-08, AC-CONFIG-09): over the fake file system
//! what is read and written when, over the real one links, permissions and what stays behind.

use std::path::Path;

use toml::Value;
use zookeepr_app::vm::config::{
    ChangeError, Config, ConfigFs, ConfigLoader, ConfigPaths, Edit, Reload, Section, Show, StdFs, TEMPLATE, Trigger,
};
use zookeepr_app::vm::keymap::{Chord, KeyLayout};
use zookeepr_app::vm::settings::shortcuts::Shortcuts;

use super::{FakeFs, applied, file, paths, started};

const FONT: &str = "terminal.font_size";

fn sixteen(_: &Config) -> Result<Edit, String> {
    Ok(Edit::Set(Value::Integer(16)))
}

fn not_saved(why: &str) -> Result<bool, ChangeError> {
    Err(ChangeError::NotSaved(why.to_owned()))
}

#[test]
fn a_change_is_written_and_applies_like_an_edit_by_hand() {
    let fs = FakeFs::default();
    fs.put(
        &file(),
        1,
        "[terminal]\nfont_size = 14 # big\n[keys]\n\"tab.new\" = \"none\"\n",
    );
    let (mut loader, _) = started(&fs);
    assert!(loader.is_set(FONT) && !loader.is_set("terminal.line_height"));
    assert_eq!(loader.change(FONT, sixteen), Ok(true));
    // An action id is one name, dots and all.
    assert_eq!(loader.change("keys.tab.new", |_| Ok(Edit::Reset)), Ok(true));
    assert_eq!(
        fs.text(&file()).as_deref(),
        Some("[terminal]\nfont_size = 16 # big\n[keys]\n")
    );
    assert!(applied(loader.check(Trigger::Action)).contains(Section::Terminal));
    assert_eq!(loader.config().terminal.font_size, 16);

    assert_eq!(loader.change(FONT, |_| Ok(Edit::Reset)), Ok(true));
    loader.check(Trigger::Action);
    assert!(!loader.is_set(FONT));
    assert_eq!(loader.config().terminal.font_size, 13);
}

/// AC-NOTIF-07: a choice made on the page counts over what alpha 7 left in the file, and taking it back takes that along.
#[test]
fn the_choice_of_who_shows_notifications_replaces_the_switch_of_alpha_7() {
    let fs = FakeFs::default();
    fs.put(&file(), 1, "[notify]\nos_toasts = false\nasks = false\n");
    let (mut loader, _) = started(&fs);
    assert!(loader.is_set("notify.show") && loader.config().notify.show == Show::Off);
    let sound = |_: &Config| Ok(Edit::Set(Value::from("sound")));
    assert_eq!(loader.change("notify.show", sound), Ok(true));
    loader.check(Trigger::Action);
    assert_eq!(loader.config().notify.show, Show::Sound);
    assert_eq!(loader.change("notify.show", |_| Ok(Edit::Reset)), Ok(true));
    loader.check(Trigger::Action);
    assert_eq!(loader.config().notify.show, Show::Zookeepr);
    assert_eq!(fs.text(&file()).as_deref(), Some("[notify]\nasks = false\n"));
}

/// AC-SSH-39: a new server is written like any other change, and decided against the entries the file has now.
#[test]
fn a_server_is_written_beside_the_ones_of_now() {
    let fs = FakeFs::default();
    fs.put(&file(), 1, "[log]\nlevel = \"warn\"\n");
    let (loader, _) = started(&fs);
    fs.put(&file(), 2, "[servers.box]\ndestination = \"dev@box\"\n");
    assert_eq!(loader.change_servers(|now| now.add("root@box", "", None)), Ok(true));
    let text = fs.text(&file()).expect("the file");
    assert!(
        text.contains("[servers.box]\ndestination = \"dev@box\"\n")
            && text.contains("[servers.box-2]\ndestination = \"root@box\"\n"),
        "{text}"
    );
    assert_eq!(loader.change_servers(|_| Ok(Vec::new())), Ok(false));
    let refused = loader.change_servers(|now| now.add("dev@box", "", None));
    assert!(matches!(refused, Err(ChangeError::Refused(_))), "{refused:?}");
}

/// AC-CONFIG-09: an edit from outside since the app last read the file, and one right before its write, both stay.
#[test]
fn an_edit_from_outside_in_between_is_kept() {
    let fs = FakeFs::default();
    fs.put(&file(), 1, "[terminal]\nfont_size = 14\n");
    let (loader, _) = started(&fs);
    fs.put(&file(), 2, "[terminal]\nfont_size = 14\n[ui]\nreduce_motion = true\n");
    fs.0.borrow_mut().others = vec!["# mine\n[terminal]\nfont_size = 15\n".to_owned()];
    assert_eq!(loader.change(FONT, sixteen), Ok(true));
    assert_eq!(
        fs.text(&file()).as_deref(),
        Some("# mine\n[terminal]\nfont_size = 16\n")
    );

    // A program that never stops writing wins.
    fs.0.borrow_mut().others = (0..5).map(|n| format!("# {n}\n")).collect();
    assert_eq!(
        loader.change(FONT, |_| Ok(Edit::Set(Value::Integer(17)))),
        not_saved("another program keeps writing config.toml")
    );
    assert_eq!(fs.text(&file()).as_deref(), Some("# 4\n"));
}

const ACTIONS: [(&str, &str); 2] = [("tab.new", "New tab"), ("palette.open", "Command palette")];

/// `edit` of the key at `path` over `before`, once for every step it takes, with another program saving `outside` right
/// before that step: the outcome and the file afterwards.
fn raced(
    (before, outside): (&str, &str),
    path: &str,
    edit: impl Fn(&Config) -> Result<Edit, String>,
) -> Vec<(Result<bool, ChangeError>, String)> {
    let mut outcomes = Vec::new();
    for step in 1.. {
        let fs = FakeFs::default();
        fs.put(&file(), 1, before);
        let actions = ACTIONS.iter().map(|(id, _)| *id).collect();
        let (loader, ..) = ConfigLoader::start(fs.clone(), paths(), actions);
        {
            let mut state = fs.0.borrow_mut();
            state.steps = 0;
            state.racing = Some((step, outside.to_owned()));
        }
        let outcome = loader.change(path, &edit);
        if fs.0.borrow().racing.is_some() {
            break;
        }
        outcomes.push((outcome, fs.text(&file()).expect("the file")));
    }
    assert!(outcomes.len() >= 5, "create, stamp, read, and two looks at the write");
    outcomes
}

/// AC-CONFIG-09: whenever another program saves during a change, both edits are in the file, with its comments, order
/// and line endings: the change is made to the file as it is, not to the page's older reading.
#[test]
fn an_edit_from_outside_at_any_step_is_kept_and_built_on() {
    let before = "[environments]\r\nhidden = [\"wsl:Arch\"]\r\n[terminal]\r\nfont_size = 14\r\n";
    let outside = "# mine\r\n[terminal]\r\nfont_size = 15 # big\r\n\r\n[environments]\r\nhidden = [\r\n  # off\r\n  \
                   \"wsl:arch\", # old\r\n]\r\n";
    let list = "  \"wsl:arch\", # old\r\n";
    type Decide<'a> = &'a dyn Fn(&Config) -> Result<Edit, String>;
    let hide: Decide<'_> = &|now| Ok(now.environments.show("wsl:Ubuntu", false));
    let show: Decide<'_> = &|now| Ok(now.environments.show("wsl:Arch", true));
    for (path, edit, after) in [
        (FONT, &sixteen as Decide<'_>, outside.replace("15", "16")),
        (
            "environments.hidden",
            hide,
            outside.replace(list, &format!("{list}  \"wsl:Ubuntu\",\r\n")),
        ),
        ("environments.hidden", show, outside.replace(list, "")),
    ] {
        for (step, outcome) in raced((before, outside), path, edit).into_iter().enumerate() {
            assert_eq!(outcome, (Ok(true), after.clone()), "{path}, step {}", step + 1);
        }
    }
}

/// AC-CONFIG-12: a chord that another action got in the file meanwhile is refused, whether pressed or an action's
/// default, and so is nothing written when the file has it already.
#[test]
fn a_shortcut_is_checked_against_the_file_it_goes_into() {
    let layout = KeyLayout::default();
    let shortcuts = |now: &Config, ask: &dyn Fn(&Shortcuts<'_>) -> Result<Edit, String>| {
        ask(&Shortcuts {
            keys: &now.keys,
            layout: &layout,
            actions: &ACTIONS,
        })
    };
    let press = |now: &Config| {
        shortcuts(now, &|s| {
            let text = s.pressed("tab.new", Chord::parse("Ctrl+Shift+Y").expect("a chord"))?;
            Ok(text.map_or(Edit::Keep, |text| Edit::Set(text.into())))
        })
    };
    let reset = |now: &Config| shortcuts(now, &|s| s.reset_clash("tab.new").map_or(Ok(Edit::Reset), Err));
    let before = "[keys]\n\"tab.new\" = \"Ctrl+Shift+J\"\n";
    let taken = |chord: &str| format!("{before}\"palette.open\" = \"{chord}\"\n");
    for (outcome, text) in raced((before, &taken("Ctrl+Shift+Y")), "keys.tab.new", press) {
        let why = "Ctrl+Shift+Y is the shortcut of Command palette. Press another one, or remove that one first";
        assert_eq!(outcome, Err(ChangeError::Refused(why.to_owned())));
        assert_eq!(text, taken("Ctrl+Shift+Y"));
    }
    for (outcome, text) in raced((before, &taken("Ctrl+Shift+T")), "keys.tab.new", reset) {
        let why = "Its default is now the shortcut of Command palette. Change that one first";
        assert_eq!(outcome, Err(ChangeError::Refused(why.to_owned())));
        assert_eq!(text, taken("Ctrl+Shift+T"));
    }
    let same = before.replace("+J", "+Y");
    for (outcome, text) in raced((before, &same), "keys.tab.new", press) {
        assert_eq!((outcome, text), (Ok(false), same.clone()));
    }
}

#[test]
fn a_file_that_cannot_be_changed_says_why_and_stays() {
    let fs = FakeFs::default();
    fs.put(&file(), 1, "[terminal]\nfont_size = 14\n");
    let (mut loader, _) = started(&fs);
    let refused = |loader: &ConfigLoader<FakeFs>| match loader.change(FONT, sixteen) {
        Err(ChangeError::NotSaved(why)) => why,
        other => panic!("not refused: {other:?}"),
    };

    fs.0.borrow_mut().refuse_write = true;
    assert_eq!(refused(&loader), "the file is read-only");
    fs.0.borrow_mut().refuse_write = false;

    // Broken since it was read: not written, and the next check finds out.
    for broken in ["[terminal\n", "terminal = 3\n"] {
        fs.put(&file(), 2, broken);
        assert!(refused(&loader).contains("config.toml"), "{broken}");
        assert_eq!(fs.text(&file()).as_deref(), Some(broken));
    }
    fs.put(&file(), 3, "[terminal\n");
    assert!(loader.broken().is_none());
    assert_eq!(loader.check(Trigger::Focus), Reload::Failed);
    assert_eq!(loader.broken().and_then(|p| p.line), Some(1));
    fs.put(&file(), 4, "[terminal]\nfont_size = \"x\"\n");
    loader.check(Trigger::Focus);
    assert!(loader.broken().is_none(), "one wrong value is not a broken file");

    fs.0.borrow_mut().read_error = true;
    assert_eq!(refused(&loader), "config.toml cannot be read (read denied)");
}

/// A deleted file starts again from the template.
#[test]
fn a_missing_file_is_written_from_the_template() {
    let fs = FakeFs::default();
    let (loader, _) = started(&fs);
    fs.remove(&file());
    assert_eq!(loader.change(FONT, sixteen), Ok(true));
    let text = fs.text(&file()).expect("written");
    assert_eq!(text, TEMPLATE.replace("#font_size = 13", "font_size = 16"));
}

/// A folder of its own with `config.toml` holding `text`, removed at the end.
struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("zookeepr-change-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        Dir(dir)
    }

    /// Boxed, as the app keeps it.
    fn loader(&self) -> ConfigLoader<Box<StdFs>> {
        ConfigLoader::start(Box::new(StdFs), ConfigPaths::new(&self.0, &self.0), Vec::new()).0
    }

    fn names(&self) -> Vec<String> {
        names(&self.0)
    }
}

fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).expect("folder");
    let mut names: Vec<String> = entries
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn a_change_goes_to_the_file_behind_the_link_with_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new("link");
    let real = dir.0.join("dotfiles");
    std::fs::create_dir(&real).expect("folder");
    std::fs::write(real.join("zk.toml"), "[terminal]\nfont_size = 14\n").expect("write");
    std::fs::set_permissions(real.join("zk.toml"), PermissionsExt::from_mode(0o640)).expect("mode");
    std::os::unix::fs::symlink("dotfiles/zk.toml", dir.0.join("config.toml")).expect("link");

    let loader = dir.loader();
    assert_eq!(loader.change(FONT, sixteen), Ok(true));
    let link = std::fs::read_link(dir.0.join("config.toml")).expect("still a link");
    assert_eq!(link, Path::new("dotfiles/zk.toml"));
    let text = std::fs::read_to_string(real.join("zk.toml")).expect("read");
    assert_eq!(text, "[terminal]\nfont_size = 16\n");
    let mode = std::fs::metadata(real.join("zk.toml"))
        .expect("stat")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o640);
    assert_eq!(names(&real), ["zk.toml"], "nothing left beside it");
}

/// AC-CONFIG-24: other users of the computer cannot read a file with variables.
#[cfg(unix)]
#[test]
fn a_file_with_variables_is_the_users_alone() {
    use std::os::unix::fs::PermissionsExt;
    use zookeepr_app::vm::settings::sheet::Kind;
    use zookeepr_app::vm::settings::sheet::steps::{For, Write};
    use zookeepr_app::vm::variables::Spot;
    use zookeepr_proto::variables::Secret;
    let dir = Dir::new("private");
    let path = dir.0.join("config.toml");
    std::fs::write(&path, "[app]\n").expect("write");
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).expect("mode");
    let mode = || std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
    let mut loader = dir.loader();
    let write = Write {
        kind: Kind::Variables,
        spot: Spot::default(),
        of: For::Put {
            of: None,
            name: "A".to_owned(),
            value: Some(Secret::new("hunter2")),
        },
    };
    assert_eq!(loader.change_sheet(&write).map(|(written, _)| written), Ok(true));
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "[app]\n\n[variables]\nA = \"hunter2\"\n"
    );
    assert_eq!(mode(), 0o600);
    // However they are written.
    for text in [
        "variables = { A = \"x\" }\n",
        "variables.A = \"x\"\n",
        "[ \"variables\" ]\nA = \"x\"\n",
    ] {
        std::fs::write(&path, text).expect("write");
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).expect("mode");
        loader.check(Trigger::Focus);
        assert_eq!(loader.change(FONT, sixteen), Ok(true), "{text}");
        assert_eq!(mode(), 0o600, "{text}");
    }
}

#[test]
fn a_read_only_file_is_not_replaced() {
    let dir = Dir::new("read-only");
    let path = dir.0.join("config.toml");
    std::fs::write(&path, "[terminal]\n").expect("write");
    let permissions = |on: bool| {
        let mut permissions = std::fs::metadata(&path).expect("stat").permissions();
        // Back on for the removal of the folder on Windows; the folder goes with the test.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(on);
        std::fs::set_permissions(&path, permissions).expect("chmod");
    };
    permissions(true);
    let loader = dir.loader();
    assert_eq!(loader.change(FONT, sixteen), not_saved("the file is read-only"));
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "[terminal]\n");
    assert_eq!(dir.names(), ["config.toml"]);
    permissions(false);
}

/// The file changed since it was read: the write is off and leaves nothing behind.
#[test]
fn a_write_over_another_state_is_off() {
    let dir = Dir::new("stale");
    let path = dir.0.join("config.toml");
    std::fs::write(&path, "one\n").expect("write");
    let read = StdFs.stamp(&path).expect("stamp");
    std::fs::write(&path, "one and two\n").expect("write");
    assert_eq!(StdFs.replace(&path, &read, "mine\n").ok(), Some(false));
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "one and two\n");
    assert_eq!(dir.names(), ["config.toml"]);
    // An editor between removing the old file and writing the new one.
    std::fs::remove_file(&path).expect("remove");
    assert_eq!(StdFs.replace(&path, &read, "mine\n").ok(), Some(false));
    assert!(dir.names().is_empty());
}

/// A file under the name a write once used for its own is somebody else's: it neither stops the write nor goes with it.
#[test]
fn a_file_left_beside_it_stays_and_is_not_in_the_way() {
    let dir = Dir::new("left");
    let loader = dir.loader();
    let left = format!(".config.toml.{}.tmp", std::process::id());
    std::fs::write(dir.0.join(&left), "theirs").expect("write");
    assert_eq!(loader.change(FONT, sixteen), Ok(true));
    assert_eq!(dir.names(), [left.clone(), "config.toml".to_owned()]);
    assert_eq!(std::fs::read_to_string(dir.0.join(&left)).expect("read"), "theirs");
}
