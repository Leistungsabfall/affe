//! Tab glyphs: prompt_toolkit's `TabsProcessor(char1='─', char2='►')` as patched.
//!
//! A tab shows as `─` repeated (cells − 1) times followed by `►`, where the cells are those up to
//! the next tab stop ([`TAB_STOP`](crate::editor::view::TAB_STOP) = 4), so a tab at a stop is 4
//! cells wide. The [layout](crate::editor::view::LineLayout) already gives the tab its cells (it
//! wraps and maps mouse clicks with them); the overlay marks the cell as a tab (class `tab`) and
//! [`glyph`] says what each of its cells shows.
//!
//! Python counts the position of a tab in *chars* (a wide character before a tab counts for 1);
//! the layout counts display cells, so the tab stops are cell-aligned after wide characters.

use super::{CellKind, Classes, LineCells};

/// The glyph before the last cell of a tab.
pub const BODY: char = '\u{2500}'; // ─
/// The glyph of the last cell of a tab.
pub const END: char = '\u{25ba}'; // ►

/// The glyph of one cell of a tab; `last` for the final cell.
pub fn glyph(last: bool) -> char {
    if last { END } else { BODY }
}

/// Gives the tabs their style.
pub fn apply(line: &mut LineCells<'_>) {
    for cell in &mut line.cells {
        if cell.kind == CellKind::Tab {
            cell.classes.insert(Classes::TAB);
        }
    }
}
