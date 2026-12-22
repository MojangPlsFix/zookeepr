//! [`StdFs`] over a real temporary directory: reads, stamps, creates without overwriting, and the loader on top.

use std::io;
use std::path::PathBuf;

use zookeepr_app::vm::config::{
    ConfigFs, ConfigLoader, ConfigPaths, Reload, Section, StdFs, TEMPLATE, Trigger, watched_dirs,
};

use super::applied;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("zookeepr-config-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn std_fs_reads_stats_and_creates_without_overwriting() {
    let dir = temp_dir("stdfs");
    let path = dir.join("nested").join("config.toml");

    assert_eq!(StdFs.stamp(&path).expect("stat missing"), None);
    assert_eq!(StdFs.read(&path).expect("read missing"), None);

    StdFs
        .create_new(&path, "[ui]\nreduce_motion = true\n")
        .expect("create with parents");
    assert!(StdFs.stamp(&path).expect("stat").is_some());
    assert_eq!(
        StdFs.read(&path).expect("read").as_deref(),
        Some("[ui]\nreduce_motion = true\n")
    );

    let err = StdFs.create_new(&path, "other").expect_err("exists");
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(
        StdFs.read(&path).expect("read").as_deref(),
        Some("[ui]\nreduce_motion = true\n")
    );

    // A directory where a file is expected is an error, not "missing".
    assert!(StdFs.read(&dir).is_err());
    // So is a path below a regular file (ENOTDIR is not NotFound).
    #[cfg(unix)]
    {
        let below = path.join("x");
        assert!(StdFs.stamp(&below).is_err());
        assert!(StdFs.read(&below).is_err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn loader_over_the_real_fs_writes_and_reloads() {
    let dir = temp_dir("loader");
    let paths = ConfigPaths::new(&dir.join("config"), &dir.join("state"));
    let (mut loader, first, _) = ConfigLoader::start(StdFs, paths.clone(), Vec::new());
    assert!(matches!(first, Reload::Applied(_)));
    assert_eq!(
        std::fs::read_to_string(paths.file()).expect("template written"),
        TEMPLATE
    );
    assert_eq!(loader.check(Trigger::Focus), Reload::Skipped);

    std::fs::write(paths.file(), "[log]\nlevel = \"debug\"\n").expect("edit");
    assert_eq!(applied(loader.check(Trigger::Action)).changed, vec![Section::Log]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// AC-CONFIG-04: the folders on the way to a linked file are all watched, whether the links are relative or not, and a
/// loop of links ends.
#[test]
fn the_folders_of_every_link_are_watched() {
    let links = [
        ("/home/u/.config/zookeepr/config.toml", "../../dotfiles/zk/config.toml"),
        (
            "/home/u/.config/zookeepr/../../dotfiles/zk/config.toml",
            "/nix/store/1/config.toml",
        ),
        ("/loop/a", "b"),
        ("/loop/b", "a"),
    ];
    // Compared as paths: Windows joins them with its own separator.
    let link = |path: &std::path::Path| {
        let found = links.iter().find(|(from, _)| std::path::Path::new(from) == path);
        found.map(|(_, to)| PathBuf::from(to))
    };
    let dirs = |file: &str| watched_dirs(file.as_ref(), link);
    assert_eq!(
        dirs("/home/u/.config/zookeepr/config.toml"),
        [
            PathBuf::from("/home/u/.config/zookeepr"),
            "/home/u/.config/zookeepr/../../dotfiles/zk".into(),
            "/nix/store/1".into()
        ]
    );
    assert_eq!(dirs("/etc/config.toml"), [PathBuf::from("/etc")]);
    assert_eq!(dirs("/loop/a"), [PathBuf::from("/loop")]);
}

/// A link that is pointed at another file with the same time and size is a change (Nix gives every file one date).
#[cfg(unix)]
#[test]
fn another_file_behind_the_link_is_a_change() {
    let dir = temp_dir("relink");
    std::fs::create_dir_all(&dir).expect("folder");
    let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
    for (name, size) in [("one", 14), ("two", 15)] {
        let path = dir.join(name);
        std::fs::write(&path, format!("[terminal]\nfont_size = {size}\n")).expect("write");
        let file = std::fs::File::options().write(true).open(&path).expect("open");
        file.set_modified(time).expect("time");
    }
    let paths = ConfigPaths::new(&dir, &dir);
    std::os::unix::fs::symlink("one", paths.file()).expect("link");
    let (mut loader, _, _) = ConfigLoader::start(StdFs, paths.clone(), Vec::new());
    assert_eq!(loader.config().terminal.font_size, 14);
    std::os::unix::fs::symlink("two", dir.join("next")).expect("link");
    std::fs::rename(dir.join("next"), paths.file()).expect("replace the link");
    assert_eq!(applied(loader.check(Trigger::Change)).changed, vec![Section::Terminal]);
    assert_eq!(loader.config().terminal.font_size, 15);
    let _ = std::fs::remove_dir_all(&dir);
}
