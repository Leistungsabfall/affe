//! The selection overlay: `HighlightSelectionProcessor` of the patched prompt_toolkit.
//!
//! Selected cells get [`Classes::SELECTED`] (reverse video). A selected *line break* is made
//! visible by an extra cell after the text of the line: a bold selected `↲`. The Python processor
//! appends it to every line the selection touches when the *next* line is touched too, which also
//! makes a selected empty line visible (it would otherwise have no cell to reverse).

use std::ops::Range;

use super::{Cell, CellKind, Classes, LineCells};

/// The glyph of the selected line break cell.
pub const NEWLINE_GLYPH: char = '\u{21b2}'; // ↲

/// The part of the selection on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSelection {
    /// The selected chars of the line (columns in chars, end exclusive); may be empty.
    pub cols: Range<usize>,
    /// Whether the line break after the line is selected.
    pub newline: bool,
}

/// `selection_range_at_line`: what the selection `selection` (a non-empty char range of the
/// document) covers of the line `line_start..line_end` (char indices, the end before the line
/// break). `None` if the selection does not touch the line. A selection that only touches the
/// line at an edge (it ends at the line start or starts at the line end) counts as touching it,
/// with no selected chars: that is what makes the `newline` of the previous line work, and what
/// Python's `intersection_start <= intersection_end` does.
pub fn at_line(
    selection: &Range<usize>,
    line_start: usize,
    line_end: usize,
) -> Option<LineSelection> {
    let from = line_start.max(selection.start);
    let to = line_end.min(selection.end);
    if from > to {
        return None;
    }
    Some(LineSelection {
        cols: from - line_start..to - line_start,
        // The next line is touched iff the selection reaches its first char, one past the break.
        newline: selection.end > line_end,
    })
}

/// Marks the selected cells and appends the `↲` cell.
pub fn apply(line: &mut LineCells<'_>, selection: &LineSelection) {
    for cell in line.cells_in(selection.cols.clone()) {
        cell.classes.insert(Classes::SELECTED);
    }
    if selection.newline {
        let char_start = line.char_len;
        line.cells.push(Cell {
            char_start,
            kind: CellKind::SelectedNewline,
            classes: Classes::SELECTED.with(Classes::SELECTED_NEWLINE),
        });
    }
}
