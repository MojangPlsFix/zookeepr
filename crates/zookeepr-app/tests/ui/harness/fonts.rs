//! Embedded fonts only (TEST-PLAN §1.2 rule 1): the files in `assets/fonts/`, loaded into a text system that has
//! no system fonts. The app's `fonts::register` (M1.U1) replaces this list once it exists, so both use one set.

use std::{borrow::Cow, sync::LazyLock};

/// `assets/fonts/` files: Geist 400/500/600, JetBrains Mono regular + italic + 600 + bold (italic), Symbols Nerd Font Mono.
pub const FILES: [&str; 9] = [
    "Geist-Regular.ttf",
    "Geist-Medium.ttf",
    "Geist-SemiBold.ttf",
    "JetBrainsMono-Variable.ttf",
    "JetBrainsMono-Italic-Variable.ttf",
    "JetBrainsMono-SemiBold.ttf",
    "JetBrainsMono-Bold.ttf",
    "JetBrainsMono-BoldItalic.ttf",
    "SymbolsNerdFontMono-Regular.ttf",
];

/// Read once per test binary; every context borrows the same bytes.
static BYTES: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| {
    let dir = super::repo_root().join("assets/fonts");
    FILES
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        })
        .collect()
});

pub fn embedded() -> Vec<Cow<'static, [u8]>> {
    BYTES.iter().map(|bytes| Cow::Borrowed(bytes.as_slice())).collect()
}
