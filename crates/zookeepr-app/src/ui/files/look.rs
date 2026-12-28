//! Lengths and colours of the files' sidebar and page (`ui-spec [metrics.files]`, `[colors.code]`).

use crate::ui::theme::{self, Color};
use crate::vm::syntax::Ink;

/// A row of the sidebar.
pub const ROW: f32 = 24.0;
pub const ROW_TEXT: f32 = 13.0;
/// The find field, and the row that chooses the comparison.
pub const BAR: f32 = 32.0;
/// The slot of a chevron and of the letter that says how a file changed.
pub const LEAD: f32 = 16.0;
pub const LEAD_GAP: f32 = 4.0;
pub const PADDING: f32 = 12.0;
pub const INDENT: f32 = 16.0;
/// The dot of a folder with changes inside.
pub const DOT: f32 = 4.0;
pub const SMALL_TEXT: f32 = 12.0;
pub const ICON: f32 = 14.0;
pub const ICON_SMALL: f32 = 12.0;
/// A button of the page's bar.
pub const TOOL: f32 = 24.0;
/// A file's header in the changes, and the page's bar.
pub const HEADER: f32 = 32.0;
/// What a line of code is higher than a terminal's row, at 100 %.
pub const LEADING: f32 = 3.0;
/// A line about the code between it: a gap, a note.
pub const NOTE: f32 = 28.0;
/// A line of a comment's text and of its head, and the room above and below.
pub const COMMENT_LINE: f32 = 20.0;
pub const COMMENT_PADDING: f32 = 8.0;
/// Beside the numbers and before the code.
pub const NUMBER_PADDING: f32 = 12.0;
pub const CODE_PADDING: f32 = 8.0;
/// Old and new lines stand beside each other from this width on.
pub const SPLIT_MIN: f32 = 720.0;

/// Behind an added and a removed line, and the words in it that changed.
pub const ADDED: Color = Color::hex(0x0d2417);
pub const REMOVED: Color = Color::hex(0x2b1013);
pub const ADDED_WORD: Color = Color::hex(0x1b4a2f);
pub const REMOVED_WORD: Color = Color::hex(0x5a2027);
/// A line that only stands elsewhere now.
pub const MOVED: Color = Color::hex(0x141a2c);
pub const MOVED_NUMBER: Color = Color::hex(0x8696bb);
/// The letters, the numbers beside changed lines and the counts.
pub const PLUS: Color = Color::hex(0x65de9a);
pub const MINUS: Color = Color::hex(0xff727c);
pub const CHANGED: Color = Color::hex(0xffc044);

/// A page of a PDF.
pub const PAPER: Color = Color::hex(0xffffff);

const KEYWORD: Color = Color::hex(0xc89aff);
const STRING: Color = PLUS;
const COMMENT: Color = theme::MUTED;
const CONSTANT: Color = CHANGED;
const TYPE: Color = Color::hex(0x55c7ff);
const NAME: Color = theme::FG_STRONG;

pub const fn ink(ink: Ink) -> Color {
    match ink {
        Ink::Keyword => KEYWORD,
        Ink::Text => STRING,
        Ink::Comment => COMMENT,
        Ink::Constant => CONSTANT,
        Ink::Type => TYPE,
        Ink::Name => NAME,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::files::{bar, pages};

    #[test]
    fn the_values_are_those_of_the_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = std::fs::read_to_string(path).expect("ui-spec").parse().expect("TOML");
        let table = |path: [&str; 2]| spec[path[0]][path[1]].as_table().expect("a table").clone();
        let metrics = [
            ("width", bar::DEFAULT_WIDTH as f32),
            ("width_min", bar::MIN_WIDTH as f32),
            ("width_max", bar::MAX_WIDTH as f32),
            ("work_min", bar::WORK_MIN),
            ("row", ROW),
            ("bar", BAR),
            ("lead", LEAD),
            ("lead_gap", LEAD_GAP),
            ("padding", PADDING),
            ("indent", INDENT),
            ("tool", TOOL),
            ("header", HEADER),
            ("leading", LEADING),
            ("note", NOTE),
            ("comment_line", COMMENT_LINE),
            ("comment_padding", COMMENT_PADDING),
            ("number_padding", NUMBER_PADDING),
            ("code_padding", CODE_PADDING),
            ("split_min", SPLIT_MIN),
        ];
        let told = table(["metrics", "files"]);
        assert_eq!(told.len(), metrics.len());
        for (key, ours) in metrics {
            assert_eq!(told[key].as_integer(), Some(ours as i64), "{key}");
        }
        let colors = [
            ("added", ADDED),
            ("removed", REMOVED),
            ("added_word", ADDED_WORD),
            ("removed_word", REMOVED_WORD),
            ("moved", MOVED),
            ("moved_number", MOVED_NUMBER),
            ("plus", PLUS),
            ("minus", MINUS),
            ("changed", CHANGED),
            ("keyword", KEYWORD),
            ("string", STRING),
            ("comment", COMMENT),
            ("constant", CONSTANT),
            ("type", TYPE),
            ("name", NAME),
        ];
        let pages = table(["metrics", "pages"]);
        assert_eq!(pages.len(), 4);
        for (key, ours) in [
            ("around", pages::AROUND),
            ("between", pages::BETWEEN),
            ("full", pages::FULL),
        ] {
            assert_eq!(pages[key].as_float(), Some(f64::from(ours)), "{key}");
        }
        assert_eq!(
            pages["paper"].as_str(),
            Some(format!("#{:06x}", PAPER.to_u32()).as_str())
        );
        let told = table(["colors", "code"]);
        assert_eq!(told.len(), colors.len());
        for (key, ours) in colors {
            assert_eq!(
                told[key].as_str(),
                Some(format!("#{:06x}", ours.to_u32()).as_str()),
                "{key}"
            );
        }
    }
}
