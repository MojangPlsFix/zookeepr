//! The settings page's change of one key through the loader (AC-CONFIG-08, AC-CONFIG-09): over the fake file system
//! what is read and written when, over the real one links, permissions and what stays behind.

use std::path::Path;

use toml::Value;
use zookeepr_app::vm::config::{ConfigFs as _, ConfigLoader, ConfigPaths, Reload, Section, StdFs, TEMPLATE, Trigger};

use super::{FakeFs, applied, file, started};

const FONT: &str = "terminal.font_size";

fn sixteen() -> Option<Value> {
    Some(Value::Integer(16))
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
    assert_eq!(loader.change(FONT, sixteen().as_ref()), Ok(()));
    // An action id is one name, dots and all.
    assert_eq!(loader.change("keys.tab.new", None), Ok(()));
    assert_eq!(
        fs.text(&file()).as_deref(),
        Some("[terminal]\nfont_size = 16 # big\n[keys]\n")
    );
    assert!(applied(loader.check(Trigger::Action)).contains(Section::Terminal));
    assert_eq!(loader.config().terminal.font_size, 16);

    assert_eq!(loader.change(FONT, None), Ok(()));
    loader.check(Trigger::Action);
    assert!(!loader.is_set(FONT));
    assert_eq!(loader.config().terminal.font_size, 13);
}

/// AC-CONFIG-09: an edit from outside since the app last read the file, and one right before its write, both stay.
#[test]
fn an_edit_from_outside_in_between_is_kept() {
    let fs = FakeFs::default();
    fs.put(&file(), 1, "[terminal]\nfont_size = 14\n");
    let (loader, _) = started(&fs);
    fs.put(&file(), 2, "[terminal]\nfont_size = 14\n[ui]\nreduce_motion = true\n");
    fs.0.borrow_mut().others = vec!["# mine\n[terminal]\nfont_size = 15\n".to_owned()];
    assert_eq!(loader.change(FONT, sixteen().as_ref()), Ok(()));
    assert_eq!(
        fs.text(&file()).as_deref(),
        Some("# mine\n[terminal]\nfont_size = 16\n")
    );

    // A program that never stops writing wins.
    fs.0.borrow_mut().others = (0..5).map(|n| format!("# {n}\n")).collect();
    let error = loader.change(FONT, Some(&Value::Integer(17))).expect_err("never quiet");
    assert_eq!(error, "another program keeps writing config.toml");
    assert_eq!(fs.text(&file()).as_deref(), Some("# 4\n"));
}

#[test]
fn a_file_that_cannot_be_changed_says_why_and_stays() {
    let fs = FakeFs::default();
    fs.put(&file(), 1, "[terminal]\nfont_size = 14\n");
    let (mut loader, _) = started(&fs);
    let refused = |loader: &ConfigLoader<FakeFs>| loader.change(FONT, sixteen().as_ref()).expect_err("refused");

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
    assert_eq!(loader.change(FONT, sixteen().as_ref()), Ok(()));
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
    assert_eq!(loader.change(FONT, sixteen().as_ref()), Ok(()));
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
    assert_eq!(
        loader.change(FONT, sixteen().as_ref()),
        Err("the file is read-only".to_owned())
    );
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
}
