//! [`StdFs`] over a real temporary directory: reads, stamps, creates without overwriting, and the loader on top.

use std::io;
use std::path::PathBuf;

use zookeepr_app::vm::config::{ConfigFs, ConfigLoader, ConfigPaths, Reload, Section, StdFs, TEMPLATE};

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

    assert_eq!(StdFs.mtime(&path).expect("stat missing"), None);
    assert_eq!(StdFs.read(&path).expect("read missing"), None);

    StdFs
        .create_new(&path, "[ui]\nreduce_motion = true\n")
        .expect("create with parents");
    assert!(StdFs.mtime(&path).expect("stat").is_some());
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
        assert!(StdFs.mtime(&below).is_err());
        assert!(StdFs.read(&below).is_err());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn loader_over_the_real_fs_writes_and_reloads() {
    let dir = temp_dir("loader");
    let paths = ConfigPaths::new(&dir.join("config"), &dir.join("state"));
    let (mut loader, first) = ConfigLoader::start(StdFs, paths.clone());
    assert!(matches!(first, Reload::Applied(_)));
    assert_eq!(
        std::fs::read_to_string(paths.file()).expect("template written"),
        TEMPLATE
    );
    assert_eq!(loader.on_focus(), Reload::Skipped);

    std::fs::write(paths.file(), "[log]\nlevel = \"debug\"\n").expect("edit");
    assert_eq!(applied(loader.reload()).diff.changed, vec![Section::Log]);
    let _ = std::fs::remove_dir_all(&dir);
}
