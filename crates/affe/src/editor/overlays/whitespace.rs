//! Whitespace glyphs: `ShowLeadingWhiteSpaceProcessor`, `ShowTrailingWhiteSpaceProcessor` and
//! `ShowMultipleWhiteSpaceProcessor`.
//!
//! Only plain spaces (U+0020, one-char graphemes) count; tabs, no-break spaces and the like do
//! not. The processors work on what is left by the previous ones: a space already replaced is not
//! a space any more, so the three kinds never overlap (leading wins over trailing for a line of
//! only spaces, and the outer spaces are never "multiple").

use super::{CellKind, Classes, LineCells};

fn show(cell: &mut super::Cell, class: Classes) {
    cell.kind = CellKind::Dot;
    cell.classes.insert(class);
}

/// The spaces at the start of the line.
pub fn apply_leading(line: &mut LineCells<'_>) {
    for cell in &mut line.cells {
        if cell.kind != CellKind::Space {
            break;
        }
        show(cell, Classes::LEADING);
    }
}

/// The spaces at the end of the line. Python looks at the last fragment, which is the `↲` of a
/// selected line break when there is one: such a line has no trailing spaces.
pub fn apply_trailing(line: &mut LineCells<'_>) {
    for cell in line.cells.iter_mut().rev() {
        if cell.kind != CellKind::Space {
            break;
        }
        show(cell, Classes::TRAILING);
    }
}

/// Runs of two or more of the remaining spaces.
pub fn apply_multiple(line: &mut LineCells<'_>) {
    let cells = &mut line.cells;
    let mut i = 0;
    while i < cells.len() {
        if cells[i].kind != CellKind::Space {
            i += 1;
            continue;
        }
        let run_end = i + cells[i..]
            .iter()
            .take_while(|c| c.kind == CellKind::Space)
            .count();
        if run_end - i >= 2 {
            for cell in &mut cells[i..run_end] {
                show(cell, Classes::MULTIPLE);
            }
        }
        i = run_end;
    }
}
