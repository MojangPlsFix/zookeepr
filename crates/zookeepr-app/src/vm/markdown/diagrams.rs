//! The diagrams of a page: its blocks of code that say they are one. Each keeps its number while the text around it or it itself
//! changes, by which its drawing is known: the last one stays until there is another.

use std::sync::Arc;

use super::{Code, Page};

/// The language of a block of code that is one.
pub(super) const LANGUAGE: &str = "mermaid";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagram {
    pub number: u32,
    /// Index into [`Page::codes`].
    pub code: u32,
    pub text: Arc<str>,
}

#[derive(Clone, Debug, Default)]
pub struct Diagrams {
    all: Vec<Diagram>,
    next: u32,
}

impl Diagrams {
    /// The diagram that block of code `code` is.
    pub fn of_code(&self, code: u32) -> Option<&Diagram> {
        let at = self.all.binary_search_by_key(&code, |diagram| diagram.code).ok()?;
        self.all.get(at)
    }

    pub fn numbered(&self, number: u32) -> Option<&Diagram> {
        self.all.iter().find(|diagram| diagram.number == number)
    }

    /// Those of `page`, which takes the place of the one before.
    pub(super) fn follow(&self, page: &Page) -> Diagrams {
        let is_one = |code: &Code| code.language.eq_ignore_ascii_case(LANGUAGE);
        let codes = (0u32..).zip(&page.codes).filter(|(_, code)| is_one(code));
        let mut old: Vec<&Diagram> = self.all.iter().collect();
        let mut all: Vec<(Option<u32>, u32, Arc<str>)> = codes
            .map(|(at, code)| {
                let text = page.text_of(code);
                let same = old.iter().position(|old| *old.text == *text);
                (same.map(|same| old.remove(same).number), at, text.into())
            })
            .collect();
        // As many as before: those that read differently were changed.
        let changed = all.iter().filter(|(number, ..)| number.is_none()).count() == old.len();
        let mut old = old.into_iter().filter(|_| changed);
        let mut next = self.next;
        let numbered = all.drain(..).map(|(number, code, text)| {
            let number = number.or_else(|| old.next().map(|old| old.number)).unwrap_or_else(|| {
                next += 1;
                next - 1
            });
            Diagram { number, code, text }
        });
        let all = numbered.collect();
        Diagrams { all, next }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::markdown::read;

    fn page(of: &[&str]) -> Page {
        let text: String = of.iter().map(|text| format!("```mermaid\n{text}\n```\n\n")).collect();
        read(&format!("{text}```rust\nx\n```\n"), &|| false).expect("a page")
    }

    #[test]
    fn a_file_of_a_diagram_is_that_alone() {
        let text: String = (1..=60).map(|line| format!("line {line}\n")).collect();
        let page = crate::vm::markdown::diagram(&text).expect("a page");
        let of = Diagrams::default().follow(&page);
        assert!(page.alone && of.all.len() == 1);
        assert_eq!(*of.all[0].text, *text.trim_end());
        for block in &page.blocks {
            assert!(
                block.text.starts_with(&format!("line {}\n", block.line)),
                "{}",
                block.line
            );
        }
    }

    #[test]
    fn a_diagram_keeps_its_number_while_it_or_the_text_around_it_changes() {
        let numbers = |of: &Diagrams| of.all.iter().map(|diagram| diagram.number).collect::<Vec<_>>();
        let first = Diagrams::default().follow(&page(&["pie", "gantt"]));
        assert_eq!(numbers(&first), [0, 1]);
        assert_eq!(first.of_code(1).map(|diagram| &*diagram.text), Some("gantt"));
        assert_eq!(first.of_code(2), None, "the Rust code");
        // One is written on.
        let changed = first.follow(&page(&["pie", "gantt\n  title x"]));
        assert_eq!(numbers(&changed), [0, 1]);
        assert_eq!(&*changed.numbered(1).expect("the second").text, "gantt\n  title x");
        // Others come before them: none takes the drawing of another.
        let more = first.follow(&page(&["flowchart", "gantt", "pie"]));
        assert_eq!(numbers(&more), [2, 1, 0]);
        let fewer = more.follow(&page(&["pie"]));
        assert_eq!(numbers(&fewer), [0]);
        assert_eq!(numbers(&fewer.follow(&page(&["pie", "gantt"]))), [0, 3]);
    }
}
