//! How well a path fits what is typed into `Find a file`: the core orders what it finds by it, and the app puts the files opened
//! last among them. Pure.

/// Whether every character of `needle` stands in `text`, in that order.
fn scattered(text: &str, needle: &str) -> bool {
    let mut chars = text.chars();
    needle.chars().all(|wanted| chars.any(|c| c == wanted))
}

/// How well `path` fits the lower-case `needle`, smaller is better; `None` not at all.
#[must_use]
pub fn fit(path: &str, needle: &str) -> Option<u8> {
    let path = path.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    Some(if name == needle {
        0
    } else if name.starts_with(needle) {
        1
    } else if name.contains(needle) {
        2
    } else if path.contains(needle) {
        3
    } else if scattered(name, needle) {
        4
    } else if scattered(&path, needle) {
        5
    } else {
        return None;
    })
}
