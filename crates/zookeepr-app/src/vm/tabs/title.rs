//! What a tab is called: titles cleaned of what programs put into them, cut, and the line that says where a tab is.

use unicode_segmentation::UnicodeSegmentation;
use zookeepr_proto::text::hidden;

use super::{TITLE_MAX_CHARS, TOOLTIP_TITLE_MAX_CHARS};

/// Spinner glyphs programs animate in their title: Braille dots, Claude Code's asterisks, circle quarters.
fn is_spinner(c: char) -> bool {
    matches!(c,
        '\u{2800}'..='\u{28ff}'
        | '\u{2722}'..='\u{2723}' | '\u{2731}' | '\u{2733}'..='\u{273e}'
        | '\u{25d0}'..='\u{25d3}' | '\u{25f4}'..='\u{25f7}')
}

/// `raw` with controls, invisible marks and spinner glyphs removed, whitespace runs collapsed to one space,
/// trimmed.
fn clean(raw: &str) -> String {
    let mut clean = String::with_capacity(raw.len());
    let mut space = false;
    for c in raw.chars() {
        if c.is_whitespace() || c.is_control() {
            space = !clean.is_empty();
        } else if !is_spinner(c) && !hidden(c) && !(c == '\u{b7}' && clean.is_empty()) {
            if space {
                clean.push(' ');
                space = false;
            }
            clean.push(c);
        }
    }
    clean
}

/// Cuts a cleaned title to `max` grapheme clusters.
pub(super) fn cut(title: &mut String, max: usize) {
    if let Some((at, _)) = title.grapheme_indices(true).nth(max) {
        title.truncate(at);
        title.truncate(title.trim_end().len());
    }
}

/// A title as the strip shows it: cleaned, at most [`TITLE_MAX_CHARS`] grapheme clusters (AC-TABS-10).
pub fn sanitize_title(raw: &str) -> String {
    let mut title = clean(raw);
    cut(&mut title, TITLE_MAX_CHARS);
    title
}

/// `raw` cleaned as a title, at most `max` grapheme clusters, the last one `…` when it is cut.
pub fn short_name(raw: &str, max: usize) -> String {
    let mut name = clean(raw);
    if name.graphemes(true).nth(max).is_some() {
        cut(&mut name, max.saturating_sub(1));
        name.push('…');
    }
    name
}

/// The tab tooltip's second line, `project › worktree`, and in brackets the `branch` the worktree's name does not say,
/// each name cleaned as a title; `None` when one of the two names is empty.
pub fn place_line(project: &str, worktree: &str, branch: Option<&str>) -> Option<String> {
    let [project, worktree] = [project, worktree].map(clean);
    let branch = branch.map(clean).filter(|branch| !branch.is_empty());
    let branch = branch.map_or_else(String::new, |branch| format!(" ({branch})"));
    (!project.is_empty() && !worktree.is_empty()).then(|| format!("{project} › {worktree}{branch}"))
}

/// Title precedence: the user's name, else the cleaned OSC title, else the harness or shell name. Uncut up to the
/// tooltip's [`TOOLTIP_TITLE_MAX_CHARS`].
pub(super) fn full_title(user: Option<&str>, osc: Option<&str>, name: &str) -> String {
    let mut title = [user, osc]
        .into_iter()
        .flatten()
        .map(clean)
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| clean(name));
    cut(&mut title, TOOLTIP_TITLE_MAX_CHARS);
    title
}
