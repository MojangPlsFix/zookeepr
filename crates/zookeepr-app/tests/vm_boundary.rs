//! `src/vm/` imports no `gpui` (AGENTS.md crate boundaries; ui/TEST-PLAN.md §2.1): view models stay pure so they
//! remain in mutation scope and testable without a UI toolkit.

use std::path::Path;

/// Rust sources under `dir`, recursively, in a stable order.
fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read src/vm")
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// Lines that name the `gpui` crates as code (comments are ignored).
fn gpui_uses(source: &str) -> Vec<(usize, String)> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let code = line.split("//").next().unwrap_or("");
            code.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|word| word == "gpui" || word.starts_with("gpui_"))
        })
        .map(|(n, line)| (n + 1, line.trim().to_string()))
        .collect()
}

#[test]
fn vm_sources_import_no_gpui() {
    let vm = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/vm");
    let mut files = Vec::new();
    rust_files(&vm, &mut files);
    assert!(!files.is_empty(), "src/vm has no sources");
    let offenders: Vec<String> = files
        .iter()
        .flat_map(|path| {
            let source = std::fs::read_to_string(path).expect("read vm source");
            gpui_uses(&source)
                .into_iter()
                .map(move |(line, text)| format!("{}:{line}: {text}", path.display()))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "src/vm must not use gpui:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn detector_flags_code_and_ignores_comments() {
    assert_eq!(gpui_uses("use gpui::Window;").len(), 1);
    assert_eq!(gpui_uses("let x = gpui_platform::application();").len(), 1);
    assert_eq!(gpui_uses("// no gpui import here").len(), 0);
    assert_eq!(gpui_uses("let gpuix = 1; let my_gpui = 2;").len(), 0);
}
