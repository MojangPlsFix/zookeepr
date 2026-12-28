//! CSV files on the page: as a table whose head stays, with the text behind the switch, copied as a spreadsheet does.

use zookeepr_app::vm::files::state::shown::{Kind, Look};
use zookeepr_app::vm::table::view::Cell;

use super::live::reading;
use crate::conn::App;
use crate::harness::Backend;

/// A German spreadsheet's: `;`, a BOM, a quoted line break, and more rows than a page holds.
fn orders() -> String {
    let mut text = "\u{feff}Order;Customer;Total\r\n1;\"Ada\nLovelace\";1.204,50\r\n".to_owned();
    for n in 2..400 {
        text += &format!("{n};Customer {n};{n},00\r\n");
    }
    text
}

fn look(app: &mut App) -> Look {
    app.read(|r, cx| r.files_hub().read(cx).files().look())
}

/// Where cell `cell` is in the window.
fn place(app: &mut App, cell: Cell) -> (f32, f32) {
    let shot = app.driver.layout();
    let page = shot.bounds_of("page.table");
    let (x, width, y, row) = app.read(|r, cx| {
        let table = &r.files_hub().read(cx).files().shown.table;
        let (x, width) = table.x_of(cell.column);
        (x, width, table.y_of(cell.row), table.lengths().row)
    });
    (page.x + x + width / 2.0, page.y + y + row / 2.0)
}

fn click(app: &mut App, cell: Cell) {
    let at = place(app, cell);
    app.driver.click_at(at);
}

/// The button goes down on `from`, moves to `to` and goes up there.
fn drag(app: &mut App, from: Cell, to: Cell) {
    let (from, to) = (place(app, from), place(app, to));
    app.driver.hold_at(from).drag_to(to).release(to);
}

fn copied(app: &mut App) -> Option<String> {
    app.driver.keys("ctrl-c");
    app.driver
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

/// AC-FILES-58, 59: a table with its head, numbers at the right, that the switch turns into its text at the same row.
#[test]
fn a_csv_file_is_a_table_and_turns_to_its_text() {
    let (mut app, _home) = reading("orders.csv", &orders(), Backend::selected());
    app.wait("the table", |a| a.driver.layout().has_id("page.table"));
    assert_eq!(look(&mut app), Look::Table);
    let (rows, numeric, head) = app.read(|r, cx| {
        let table = r.files_hub().read(cx).files().shown.table.table().clone();
        let numeric: Vec<bool> = table.columns.iter().map(|column| column.numeric).collect();
        (table.rows(), numeric, table.cell(0, 0).to_owned())
    });
    assert_eq!((rows, numeric, head.as_str()), (400, vec![true, false, true], "Order"));

    app.driver.keys("pagedown pagedown");
    let line = app.read(|r, cx| r.files_hub().read(cx).files().shown.table.line());
    assert!(line > 20, "{line}");
    app.driver.keys("v");
    assert_eq!(look(&mut app), Look::Code);
    assert_eq!(app.read(|r, cx| r.files_hub().read(cx).files().file.top_line()), line);
    assert_eq!(app.read(|r, _| r.ui_state().files.code.clone()), [Kind::Table]);
    app.driver.keys("v");
    assert_eq!(look(&mut app), Look::Table);
}

/// AC-FILES-60: cells are selected as a rectangle and copied as their text; the head stays while the rows scroll.
#[test]
fn cells_are_selected_and_copied() {
    let (mut app, _home) = reading("orders.csv", &orders(), Backend::selected());
    app.wait("the table", |a| a.driver.layout().has_id("page.table"));
    let cell = |row, column| Cell { row, column };
    click(&mut app, cell(1, 1));
    assert_eq!(copied(&mut app).as_deref(), Some("Ada\nLovelace"));
    drag(&mut app, cell(1, 1), cell(2, 2));
    assert_eq!(
        copied(&mut app).as_deref(),
        Some("\"Ada\nLovelace\"\t1.204,50\nCustomer 2\t2,00")
    );

    app.driver.keys("end");
    click(&mut app, cell(0, 1));
    assert_eq!(copied(&mut app).as_deref(), Some("Customer"), "the head is still there");
    app.driver.keys("ctrl-a");
    assert_eq!(
        copied(&mut app).map(|text| text.lines().count()),
        Some(401),
        "a line more for the break in a cell"
    );
}
