//! The two-column git diff prefix (`get_line_prefix` of `149165e:src/util/gui_helper.py`): in front of every
//! row of the text, between the line numbers and the text, a mark in the colour of the change
//! followed by a blank, or two blanks for a line without a mark.
//!
//! | mark | first row of the line | wrapped rows (and line 0) |
//! |---|---|---|
//! | added | `█` in `git-added` | `█` |
//! | modified | `█` in `git-modified` | `█` |
//! | deleted | `▂` in `git-deleted` | `█` in `git-deleted` |
//! | none | blank | blank |
//!
//! A deletion is shown with the low block `▂`, as a mark *between* lines, except on line 0 (where
//! the removal was above the first line, so the whole line is marked) and on continuation rows
//! (where a low block in the middle of a line would look like part of the text).

use igel::style::Style;
use igel::{Buffer, Rect, RenderCtx};

use super::super::view::ScreenRow;
use crate::git::{GitMarks, Mark};

/// The glyph and the style class of the mark column of a row, `None` for a blank one. `line` is
/// the logical line and `wrap_count` the index of the row in it (0 for its first row).
pub fn cell(mark: Option<Mark>, line: usize, wrap_count: usize) -> Option<(char, &'static str)> {
    Some(match mark? {
        Mark::Added => ('█', "class:git-added"),
        Mark::Modified => ('█', "class:git-modified"),
        Mark::Deleted if line == 0 || wrap_count > 0 => ('█', "class:git-deleted"),
        Mark::Deleted => ('▂', "class:git-deleted"),
    })
}

/// Draws the prefix into `area` (the columns between the line numbers and the text, as tall as the
/// text window) for the `rows` the text window displayed. The area is already filled with `base`.
pub fn draw(
    buf: &mut Buffer,
    area: Rect,
    rows: &[ScreenRow],
    marks: &GitMarks,
    base: Style,
    ctx: &RenderCtx<'_>,
) {
    if area.is_empty() || marks.is_empty() {
        return;
    }
    for (y, row) in rows.iter().enumerate().take(usize::from(area.height)) {
        if let Some((glyph, class)) = cell(marks.get(row.line), row.line, row.row) {
            let mut utf8 = [0; 4];
            let style = base.merge(ctx.style(class));
            buf.set_string(
                area.x,
                area.y + y as u16,
                glyph.encode_utf8(&mut utf8),
                style,
            );
        }
    }
}
