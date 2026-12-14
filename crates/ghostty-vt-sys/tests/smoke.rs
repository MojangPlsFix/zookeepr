//! S1 parse check through the crate's generated bindings (AC-VT-02).
#![cfg(any(target_os = "linux", target_os = "windows"))]

use ghostty_vt_sys::*;
use std::ptr;

struct Cell {
    codepoint: u32,
    has_text: bool,
    style: GhosttyStyle,
}

/// Reads the cell at (`x`, `y`) of the active area. `terminal` must be a live terminal.
fn cell(terminal: GhosttyTerminal, x: u16, y: u32) -> Cell {
    let point = GhosttyPoint {
        tag: GhosttyPointTag_GHOSTTY_POINT_TAG_ACTIVE,
        value: GhosttyPointValue {
            coordinate: GhosttyPointCoordinate { x, y },
        },
    };
    let mut gref = GhosttyGridRef {
        node: ptr::null_mut(),
        x: 0,
        y: 0,
    };
    let mut raw: GhosttyCell = 0;
    let mut out = Cell {
        codepoint: 0,
        has_text: false,
        style: GhosttyStyle {
            fg_color: GhosttyStyleColor {
                tag: 0,
                value: GhosttyStyleColorValue { palette: 0 },
            },
            bg_color: GhosttyStyleColor {
                tag: 0,
                value: GhosttyStyleColorValue { palette: 0 },
            },
            underline_color: GhosttyStyleColor {
                tag: 0,
                value: GhosttyStyleColorValue { palette: 0 },
            },
            flags: 0,
            reserved: 0,
        },
    };
    // SAFETY: `terminal` is live, every out pointer is a valid local of the type the header documents for the
    // query (GhosttyGridRef, GhosttyCell, uint32_t, bool, GhosttyStyle), and the grid ref is used before any write.
    unsafe {
        assert_eq!(
            ghostty_terminal_grid_ref(terminal, point, &mut gref),
            GhosttyResult_GHOSTTY_SUCCESS
        );
        assert_eq!(ghostty_grid_ref_cell(&gref, &mut raw), GhosttyResult_GHOSTTY_SUCCESS);
        let cp = (&raw mut out.codepoint).cast();
        assert_eq!(
            ghostty_cell_get(raw, GhosttyCellData_GHOSTTY_CELL_DATA_CODEPOINT, cp),
            GhosttyResult_GHOSTTY_SUCCESS
        );
        let text = (&raw mut out.has_text).cast();
        assert_eq!(
            ghostty_cell_get(raw, GhosttyCellData_GHOSTTY_CELL_DATA_HAS_TEXT, text),
            GhosttyResult_GHOSTTY_SUCCESS
        );
        assert_eq!(
            ghostty_grid_ref_style(&gref, &mut out.style),
            GhosttyResult_GHOSTTY_SUCCESS
        );
    }
    out
}

fn fg_palette(c: &Cell) -> Option<u8> {
    let fg = c.style.fg_color;
    if GhosttyStyleColorTag::from(fg.tag) == GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_PALETTE {
        // SAFETY: `palette` is the active union field when the tag says PALETTE (style.h).
        Some(unsafe { fg.value.palette })
    } else {
        None
    }
}

#[test]
fn parse_red_cell() {
    let mut terminal: GhosttyTerminal = ptr::null_mut();
    // SAFETY: a NULL allocator selects the library default; `terminal` is a valid out pointer.
    let r = unsafe { ghostty_terminal_new(ptr::null(), &mut terminal, 80, 24) };
    assert_eq!(r, GhosttyResult_GHOSTTY_SUCCESS);
    assert!(!terminal.is_null());

    let input = b"\x1b[31mhi";
    // SAFETY: `terminal` is live and `input` is valid for `input.len()` bytes.
    unsafe { ghostty_terminal_vt_write(terminal, input.as_ptr(), input.len()) };

    let (h, i, empty) = (cell(terminal, 0, 0), cell(terminal, 1, 0), cell(terminal, 2, 0));
    // SAFETY: `terminal` came from ghostty_terminal_new and is not used afterwards.
    unsafe { ghostty_terminal_free(terminal) };

    assert_eq!((h.codepoint, h.has_text, fg_palette(&h)), ('h' as u32, true, Some(1)));
    assert_eq!((i.codepoint, i.has_text, fg_palette(&i)), ('i' as u32, true, Some(1)));
    assert_eq!((empty.codepoint, empty.has_text), (0, false));
    assert_eq!(
        GhosttyStyleColorTag::from(empty.style.fg_color.tag),
        GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_NONE
    );
}
