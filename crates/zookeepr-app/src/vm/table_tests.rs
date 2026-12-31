use std::sync::Arc;

use super::view::{Cell, Lengths, TableView};
use super::*;

fn cells(table: &Table) -> Vec<Vec<&str>> {
    let columns = table.columns.len();
    (0..table.rows())
        .map(|row| (0..columns).map(|column| table.cell(row, column)).collect())
        .collect()
}

#[test]
fn quoted_fields_keep_their_separators_quotes_and_lines() {
    let text = "name,note\n\"a, b\",\"said \"\"no\"\"\"\n\"two\nlines\",x\nlast,\"never closed\n";
    let table = Table::read(text, ',', false);
    assert_eq!(
        cells(&table),
        [
            vec!["name", "note"],
            vec!["a, b", "said \"no\""],
            vec!["two\nlines", "x"],
            vec!["last", "never closed\n"],
        ]
    );
    // The third row begins where its quote opens, the fourth behind the line inside it.
    assert_eq!((table.line(2), table.line(3), table.row_of(4)), (3, 5, 2));
}

#[test]
fn a_mark_at_the_start_and_rows_of_different_length() {
    let table = Table::read("\u{feff}a;b;c\n1;2\n\n3;4;5;6\n", ';', false);
    assert_eq!(
        cells(&table),
        [
            vec!["a", "b", "c", ""],
            vec!["1", "2", "", ""],
            vec!["", "", "", ""],
            vec!["3", "4", "5", "6"],
        ]
    );
    assert_eq!(table.cut, None);
}

#[test]
fn the_separator_is_the_one_the_first_row_has_most_of() {
    let of = |name, text| separator(name, text);
    assert_eq!(of("a.csv", "name,city\n"), ',');
    // As a German spreadsheet writes it, with decimal commas in the cells.
    assert_eq!(of("a.csv", "Name;Preis;Menge\nApfel;1,50;3\n"), ';');
    assert_eq!(of("a.csv", "\"a;b;c;d\",x\n"), ',', "what is in quotes does not count");
    assert_eq!(of("a.tsv", "a,b,c\td\n"), '\t');
    assert_eq!(of("a.csv", "one\ttwo\n"), '\t');
    assert_eq!(of("a.csv", "alone\n1;2;3;4\n"), ',');
}

#[test]
fn a_column_is_of_numbers_when_most_of_its_cells_are() {
    for number in ["1", "-2.5", "1.234,50", "12 %", "€ 3", "1'000", "+7", "1 000 €", ".5"] {
        assert!(is_number(number), "{number}");
    }
    for word in ["", "-", "n/a", "2026-12-28", "a1", "1a", "12:30", "v2"] {
        assert!(!is_number(word), "{word}");
    }
    let table = Table::read("id,when,sum\nA,2026-01-01,5\nB,2026-01-02,n/a\nC,,7\n", ',', false);
    let numeric: Vec<bool> = table.columns.iter().map(|column| column.numeric).collect();
    assert_eq!(numeric, [false, false, true]);
}

#[test]
fn a_column_is_as_wide_as_its_content_up_to_a_limit() {
    let long = "x".repeat(200);
    let table = Table::read(&format!("a,b,c\nab,{long},\"1\n2\"\n"), ',', false);
    let widths: Vec<u16> = table.columns.iter().map(|column| column.width).collect();
    assert_eq!(widths, [2, WIDTH_MAX, 3]);
    assert_eq!(table.cell(1, 1).len(), 200, "the text stays whole");
}

#[test]
fn a_cut_file_says_so_and_leaves_out_its_last_row() {
    let table = Table::read("a,b\n1,2\n3,", ',', true);
    assert_eq!(cells(&table), [vec!["a", "b"], vec!["1", "2"]]);
    assert_eq!(table.cut, Some(CUT));
    let wide = Table::read(&",".repeat(COLUMNS_MAX + 5), ',', false);
    assert_eq!((wide.columns.len(), wide.cut), (COLUMNS_MAX, Some(CUT_COLUMNS)));
}

/// Rows of 20 px and characters of 10 px with 5 px around, on a view 100 × 100.
fn view(text: &str) -> TableView {
    let mut view = TableView::default();
    view.read(Arc::new(Table::read(text, ',', false)));
    let lengths = Lengths {
        row: 20.0,
        advance: 10.0,
        pad: 5.0,
        margin: 0.0,
    };
    view.set_size(lengths, 100.0, 100.0);
    view
}

fn numbered(rows: usize) -> String {
    let mut text = "number,square\n".to_owned();
    for n in 1..rows {
        text += &format!("{n},{}\n", n * n);
    }
    text
}

#[test]
fn only_the_rows_in_sight_are_given_and_the_head_stays() {
    let mut view = view(&numbered(1000));
    assert_eq!((view.rows(), view.y_of(0), view.y_of(1)), (1..6, 0.0, 20.0));
    view.scroll_by(1000.0);
    assert_eq!((view.rows(), view.y_of(0), view.y_of(51)), (51..56, 0.0, 20.0));
    view.scroll_to(f64::MAX);
    assert_eq!(view.rows(), 996..1000);
    // The head is under the pointer at the top, whatever is scrolled under it.
    assert_eq!(view.cell_at(0.0, 10.0), Some(Cell { row: 0, column: 0 }));
    assert_eq!(view.cell_at(0.0, 30.0), Some(Cell { row: 996, column: 0 }));
}

#[test]
fn columns_beside_the_view_are_scrolled_to() {
    let mut view = view("abcdefgh,abcdefgh,abcdefgh\n");
    assert_eq!(
        (view.columns(), view.x_of(1), view.widest()),
        (0..2, (90.0, 90.0), 170.0)
    );
    view.scroll_left(1000.0);
    assert_eq!((view.left(), view.columns()), (170.0, 1..3));
    assert_eq!(view.cell_at(0.0, 0.0), Some(Cell { row: 0, column: 1 }));
}

#[test]
fn a_line_that_is_named_comes_below_the_head() {
    let mut view = view(&numbered(100));
    view.show_line(41);
    assert_eq!((view.line(), view.rows().start), (41, 40));
    // Before anything was laid out it waits for that.
    let mut fresh = TableView::default();
    fresh.read(Arc::new(Table::read(&numbered(100), ',', false)));
    fresh.show_line(41);
    assert_eq!(fresh.line(), 41);
    fresh.set_size(view.lengths(), 100.0, 100.0);
    assert_eq!(fresh.line(), 41);
}

#[test]
fn a_rectangle_of_cells_is_copied_as_a_spreadsheet_pastes_it() {
    let mut view = view("name,note,x\nada,\"a\ttab and \"\"q\"\"\",1\nbob,,2\n");
    assert_eq!(view.copy(), None);
    view.press(Cell { row: 1, column: 0 });
    assert_eq!(view.copy().as_deref(), Some("ada"));
    view.extend(Cell { row: 2, column: 1 });
    assert_eq!(view.copy().as_deref(), Some("ada\t\"a\ttab and \"\"q\"\"\"\nbob\t"));
    view.select_all();
    assert_eq!(view.copy().map(|text| text.lines().count()), Some(3));
    // Written anew with less in it, the selection stays within.
    view.read(Arc::new(Table::read("name\n", ',', false)));
    assert_eq!(view.selected(), Some((0..1, 0..1)));
}

/// Cells are found row by row, the head too, and come in sight below it.
#[test]
fn a_cell_that_was_found_comes_in_sight() {
    let look = |view: &mut TableView, text: &str| view.look_for(crate::vm::needle::Needle::new(text).as_ref());
    let rows: String = (1..100)
        .map(|row| format!("{row},{}\n", if row == 60 { "Total" } else { "x" }))
        .collect();
    let mut view = view(&format!("total,sum\n{rows}"));
    let laid_out = |view: &mut TableView| {
        let (lengths, height) = (view.lengths(), view.height());
        view.set_size(lengths, 100.0, height);
        view.position()
    };
    look(&mut view, "total");
    assert_eq!((view.hits().all(), view.hits().at()), (&[(0, 0), (60, 1)][..], Some(0)));
    assert_eq!(laid_out(&mut view), 0.0);
    view.step_hit(true);
    assert!(laid_out(&mut view) > 0.0 && view.rows().contains(&60));
    assert!(view.y_of(60) >= 2.0 * view.lengths().row && view.columns().contains(&1));
    assert_eq!(
        (view.found(60, 1), view.found(0, 0), view.found(59, 1)),
        ((true, true), (true, false), (false, false))
    );
    view.select_hit();
    assert_eq!(view.copy().as_deref(), Some("Total"));
}

/// One wide row among many short ones: what is looked through and copied is the cells there are.
#[test]
fn one_wide_row_makes_no_work_of_the_others() {
    let text = format!("{}end\n{}", "a,".repeat(COLUMNS_MAX - 1), "x\n".repeat(400_000));
    let mut view = view(&text);
    let started = std::time::Instant::now();
    view.look_for(crate::vm::needle::Needle::new("x").as_ref());
    assert_eq!(view.hits().all().len(), 400_000);
    view.select_all();
    assert_eq!(
        view.copy().map(|text| text.len()),
        Some(text.len() - 1),
        "no tabs for cells that are not there"
    );
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

/// He goes to a match, and before the next frame the file is there with fewer columns.
#[test]
fn a_match_that_is_gone_is_not_gone_to() {
    let mut view = view("a,b,x\n1,2,x\n");
    view.look_for(crate::vm::needle::Needle::new("x").as_ref());
    view.step_hit(true);
    view.read(Arc::new(Table::read("a,b\n1,2\n", ',', false)));
    view.set_size(view.lengths(), 100.0, 100.0);
    assert_eq!((view.position(), view.hits().gone_to()), (0.0, None));
}
