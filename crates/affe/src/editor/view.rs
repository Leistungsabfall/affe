//! Soft-wrap layout of one logical line and the viewport arithmetic of the editor, independent of
//! any widget so it can be tested directly.
//!
//! A *logical line* is a line of the buffer; it is shown as one or more *rows* of at most `width`
//! cells. Wrapping is by display cells: a grapheme is never split, and a (wide) grapheme that does
//! not fit in what is left of a row starts the next one (the unused cell stays blank), like
//! prompt_toolkit. A tab takes the cells up to the next multiple of [`TAB_STOP`], counted in display
//! cells from the start of the logical line (so a wide character before it counts for 2, where
//! prompt_toolkit's `TabsProcessor` counts it for 1); the overlays draw those cells as `─…►`
//! (see [`super::overlays`]).
//!
//! The cursor sits on the cell where its character is drawn. At the end of a line whose last row
//! is full the cursor needs a cell that does not exist: it goes to column 0 of a *virtual* row
//! one past the last (see [`LineLayout::cursor_pos`]), and the viewport arithmetic accounts for
//! that row.

use std::ops::Range;

use igel::Rect;
use igel::text::grapheme_cells;

/// Tab stops every 4 cells (prompt_toolkit's `TabsProcessor` default).
pub const TAB_STOP: usize = 4;

/// One drawn unit: a grapheme, or one cell of an expanded tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// Byte range of the grapheme in the line text (empty for the expansion of a tab, which is
    /// drawn as spaces).
    pub bytes: Range<usize>,
    /// Width in cells (0 for characters that draw nothing).
    pub width: usize,
    /// Index (in chars, from the start of the line) of the grapheme this piece shows.
    pub char_start: usize,
    /// Whether the piece is a cell of an expanded tab.
    pub tab: bool,
    /// Whether the piece is the last cell of an expanded tab (where the `►` of the tab glyph
    /// goes; the cells before it get the `─`). `false` for pieces that are not tab cells.
    pub tab_end: bool,
}

/// A logical line laid out for a given width.
#[derive(Debug, Clone)]
pub struct LineLayout {
    text: String,
    pieces: Vec<Piece>,
    /// For each row, the range of `pieces` it shows.
    rows: Vec<Range<usize>>,
    width: usize,
    /// The number of chars of the text (the char index of the end of the line).
    chars: usize,
}

impl LineLayout {
    /// Lays out `text` (one line without its terminator) in rows of `width` cells (at least 1).
    pub fn new(text: String, width: usize) -> LineLayout {
        let width = width.max(1);
        let mut pieces = Vec::new();
        let mut rows = Vec::new();
        let mut row_start = 0;
        let mut used = 0; // cells used in the current row
        let mut column = 0; // cells since the start of the logical line (for tab stops)
        let mut chars = 0;
        for g in grapheme_cells(&text) {
            let tab = g.text == "\t";
            let cells = if tab {
                TAB_STOP - column % TAB_STOP
            } else {
                g.width
            };
            let char_start = chars;
            chars += g.text.chars().count();
            if tab {
                for i in 0..cells {
                    wrap_if_full(&mut rows, &mut row_start, &mut used, 1, width, pieces.len());
                    pieces.push(Piece {
                        bytes: g.offset..g.offset,
                        width: 1,
                        char_start,
                        tab: true,
                        tab_end: i + 1 == cells,
                    });
                    used += 1;
                }
            } else {
                wrap_if_full(
                    &mut rows,
                    &mut row_start,
                    &mut used,
                    cells,
                    width,
                    pieces.len(),
                );
                pieces.push(Piece {
                    bytes: g.offset..g.offset + g.text.len(),
                    width: cells,
                    char_start,
                    tab: false,
                    tab_end: false,
                });
                used += cells;
            }
            column += cells;
        }
        rows.push(row_start..pieces.len());
        LineLayout {
            text,
            pieces,
            rows,
            width,
            chars,
        }
    }

    /// The text of the line.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The number of rows (at least 1; an empty line is one blank row).
    pub fn height(&self) -> usize {
        self.rows.len()
    }

    /// The number of chars of the line: the char index of its end.
    pub fn char_len(&self) -> usize {
        self.chars
    }

    /// The pieces drawn in row `row` (empty for a row past the end).
    pub fn row(&self, row: usize) -> &[Piece] {
        self.rows
            .get(row)
            .map_or(&[][..], |range| &self.pieces[range.clone()])
    }

    /// The text of a (non-tab) piece.
    pub fn piece_text(&self, piece: &Piece) -> &str {
        &self.text[piece.bytes.clone()]
    }

    /// The `(row, column)` of the cell where the cursor at char index `index` of the line is
    /// shown. `index` is on a grapheme boundary; the end of the line is the number of chars in it. May return
    /// a row equal to [`height`](Self::height) (the virtual row, see the module docs).
    pub fn cursor_pos(&self, index: usize) -> (usize, usize) {
        for (r, range) in self.rows.iter().enumerate() {
            let mut x = 0;
            for piece in &self.pieces[range.clone()] {
                if piece.char_start == index {
                    return (r, x);
                }
                x += piece.width;
            }
        }
        // After the last piece.
        let last = self.rows.len() - 1;
        let x: usize = self.row(last).iter().map(|p| p.width).sum();
        if x >= self.width {
            (last + 1, 0)
        } else {
            (last, x)
        }
    }

    /// The height including the virtual row the cursor at `index` would need.
    pub fn height_with_cursor(&self, index: usize) -> usize {
        self.height().max(self.cursor_pos(index).0 + 1)
    }
}

/// Starts a new row when a piece of `cells` cells does not fit in the current one (and the row is
/// not empty: a piece wider than the row stands alone and is clipped when drawn).
fn wrap_if_full(
    rows: &mut Vec<Range<usize>>,
    row_start: &mut usize,
    used: &mut usize,
    cells: usize,
    width: usize,
    next_piece: usize,
) {
    if *used > 0 && *used + cells > width {
        rows.push(*row_start..next_piece);
        *row_start = next_piece;
        *used = 0;
    }
}

/// The first visible row: row `row` of logical line `line`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scroll {
    /// The logical line shown at the top.
    pub line: usize,
    /// Which row of that line is the top row (0 unless a long line is partly scrolled out).
    pub row: usize,
}

/// Where the cursor is, for [`scroll_to_cursor`]: its logical line and the layout of that line.
pub struct CursorLine<'a> {
    /// Logical line of the cursor.
    pub line: usize,
    /// Char index of the cursor in the line.
    pub index: usize,
    /// The layout of that line.
    pub layout: &'a LineLayout,
}

/// Returns the scroll offset that keeps the cursor visible in a viewport of `height` rows,
/// changing `current` as little as possible: unchanged if the cursor row is visible, the cursor
/// row at the top if it is above, at the bottom if it is below. `line_height(i)` gives the height
/// of logical line `i` (only called for lines at or before the cursor line) and `line_count` the
/// number of logical lines (to clamp a stale scroll offset after the text shrank).
pub fn scroll_to_cursor(
    current: Scroll,
    cursor: &CursorLine<'_>,
    height: usize,
    line_count: usize,
    mut line_height: impl FnMut(usize) -> usize,
) -> Scroll {
    let height = height.max(1);
    let (cursor_row, _) = cursor.layout.cursor_pos(cursor.index);

    // A stale offset (text deleted, window resized) is clamped first.
    let mut top = current;
    if top.line >= line_count {
        top = Scroll {
            line: line_count.saturating_sub(1),
            row: 0,
        };
    }
    if top.line == cursor.line {
        top.row = top
            .row
            .min(cursor.layout.height_with_cursor(cursor.index) - 1);
    } else {
        top.row = top.row.min(line_height(top.line).saturating_sub(1));
    }

    let cursor_at = Scroll {
        line: cursor.line,
        row: cursor_row,
    };
    if (cursor_at.line, cursor_at.row) < (top.line, top.row) {
        return cursor_at;
    }

    // Rows from the top row to the cursor row, counting at most `height` of them: every line has
    // at least one row, so more than `height` lines apart is already out of view.
    let below = if cursor.line - top.line >= height {
        true
    } else {
        let mut rows = 0;
        for l in top.line..cursor.line {
            let h = if l == top.line {
                line_height(l) - top.row
            } else {
                line_height(l)
            };
            rows += h;
            if rows >= height {
                break;
            }
        }
        let offset = if top.line == cursor.line {
            cursor_row - top.row
        } else {
            rows + cursor_row
        };
        offset >= height
    };
    if !below {
        return top;
    }

    // Put the cursor row on the last viewport row: walk back `height - 1` rows from it.
    let mut need = height - 1;
    if cursor_row >= need {
        return Scroll {
            line: cursor.line,
            row: cursor_row - need,
        };
    }
    need -= cursor_row;
    let mut line = cursor.line;
    while line > 0 {
        line -= 1;
        let h = line_height(line);
        if h >= need {
            return Scroll {
                line,
                row: h - need,
            };
        }
        need -= h;
    }
    Scroll::default()
}

/// One row of the text window as drawn: row `row` of logical line `line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRow {
    /// The logical line shown.
    pub line: usize,
    /// Which row of that line (0 for the first row; a virtual row after a full last row counts).
    pub row: usize,
}

/// What a mouse position refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Left of the text: the line-number margin, the git blame margin or the diff prefix. It has
    /// no column meaning, so only the line counts (a click there goes to column 0).
    Margin,
    /// A char index in the line (on a grapheme boundary; the number of chars means the end).
    Char(usize),
}

/// The result of [`hit_test`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    /// The logical line.
    pub line: usize,
    /// Where in it.
    pub place: Place,
}

/// The char index of the grapheme drawn at cell `cell` of row `row` of `layout`, counted from
/// the left edge of the text.
///
/// This is what prompt_toolkit's mouse handler finds by trying `x`, `x - 1`, ... until it hits a
/// drawn cell:
///
/// - either cell of a wide grapheme gives that grapheme, and any cell of an expanded tab gives
///   the tab;
/// - right of what the row shows (the end of a line, or the blank cell a wide grapheme left at a
///   wrap) gives the last grapheme of the row, except that on the *last* row of the line the cell
///   after the last grapheme is the end of the line (the cursor cell), as long as there is room
///   for it in the row.
pub fn index_at(layout: &LineLayout, row: usize, cell: usize) -> usize {
    let pieces = layout.row(row);
    let mut x = 0;
    for piece in pieces {
        if cell < x + piece.width {
            return piece.char_start;
        }
        x += piece.width;
    }
    let last_row = row + 1 >= layout.height();
    match pieces.last() {
        Some(last) if !(last_row && x < layout.width) => last.char_start,
        _ => layout.char_len(),
    }
}

/// Maps the screen cell `(x, y)` to a line and position, for the text window of the last render.
///
/// - `text_area` is where the text is drawn; `rows` lists the rows drawn in it, top to bottom.
///   `layout(line)` lays out a logical line at the width of the text area.
/// - Below the last drawn row (and above the first one, for a drag that left the window) the
///   nearest row counts: clicking under the text selects in the last line.
/// - Left of the text area (the margins) gives [`Place::Margin`]; right of it (the scrollbar)
///   behaves like clicking at the end of the row.
///
/// `None` if nothing was drawn (an empty text area).
pub fn hit_test(
    text_area: Rect,
    rows: &[ScreenRow],
    x: u16,
    y: u16,
    mut layout: impl FnMut(usize) -> LineLayout,
) -> Option<Hit> {
    let last = rows.len().checked_sub(1)?;
    let row = rows[usize::from(y.saturating_sub(text_area.y)).min(last)];
    if x < text_area.x {
        return Some(Hit {
            line: row.line,
            place: Place::Margin,
        });
    }
    let cell = usize::from(x - text_area.x);
    Some(Hit {
        line: row.line,
        place: Place::Char(index_at(&layout(row.line), row.row, cell)),
    })
}

/// The space the editor reserves around the text (see [`super::margins`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Margins {
    /// Total width of the margins left of the text (git blame, line numbers).
    pub left: u16,
    /// Total width of the margins right of the text (scrollbar, minimap).
    pub right: u16,
    /// Width of the prefix drawn inside the text window in front of every row (the git diff
    /// marks); it is not available to the text, so wrapping excludes it.
    pub prefix: u16,
}

impl Margins {
    /// The rectangle left for the text inside `area`: what remains after the left margins, the
    /// prefix and the right margins (empty if they do not fit).
    pub fn text_area(self, area: Rect) -> Rect {
        let before = self.left.saturating_add(self.prefix).min(area.width);
        let used = before.saturating_add(self.right).min(area.width);
        Rect::new(area.x + before, area.y, area.width - used, area.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(text: &str, width: usize) -> LineLayout {
        LineLayout::new(text.to_owned(), width)
    }

    fn rows(l: &LineLayout) -> Vec<String> {
        (0..l.height())
            .map(|r| {
                l.row(r)
                    .iter()
                    .map(|p| {
                        if p.tab {
                            " ".to_owned()
                        } else {
                            l.piece_text(p).to_owned()
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn short_and_empty_lines_are_one_row() {
        assert_eq!(rows(&layout("abc", 10)), ["abc"]);
        assert_eq!(rows(&layout("", 10)), [""]);
        assert_eq!(layout("", 10).height(), 1);
    }

    #[test]
    fn long_lines_wrap_by_cells() {
        assert_eq!(rows(&layout("abcdefghij", 4)), ["abcd", "efgh", "ij"]);
        assert_eq!(rows(&layout("abcdefgh", 4)), ["abcd", "efgh"]);
    }

    #[test]
    fn wide_graphemes_are_not_split_at_the_boundary() {
        // 世 needs 2 cells but only 1 is left in the first row.
        assert_eq!(rows(&layout("abc世d", 4)), ["abc", "世d"]);
        assert_eq!(rows(&layout("世世世", 4)), ["世世", "世"]);
        // A grapheme wider than the row stands alone.
        assert_eq!(rows(&layout("a世", 1)), ["a", "世"]);
    }

    #[test]
    fn combining_marks_and_emoji_sequences_stay_together() {
        let l = layout("e\u{301}x👨‍👩‍👧y", 3);
        // é (1 cell) x (1) family (2): the family does not fit after 2 cells.
        assert_eq!(rows(&l), ["e\u{301}x", "👨‍👩‍👧y"]);
    }

    #[test]
    fn tabs_expand_to_the_next_tab_stop_across_the_whole_line() {
        let l = layout("a\tb", 80);
        assert_eq!(rows(&l), ["a   b"]);
        assert_eq!(rows(&layout("\t\t", 80)), ["        "]);
        // Tab stops are counted from the start of the logical line, not of the wrapped row.
        let l = layout("abcdef\tx", 5);
        // a b c d e | f + 2 spaces (to column 8) x
        assert_eq!(rows(&l), ["abcde", "f  x"]);
    }

    #[test]
    fn cursor_positions() {
        let l = layout("abcdefghij", 4);
        assert_eq!(l.cursor_pos(0), (0, 0));
        assert_eq!(l.cursor_pos(3), (0, 3));
        assert_eq!(l.cursor_pos(4), (1, 0)); // at a wrap boundary: start of the next row
        assert_eq!(l.cursor_pos(10), (2, 2)); // end of the line
        // Full last row: the cursor needs a virtual row.
        let l = layout("abcd", 4);
        assert_eq!(l.cursor_pos(4), (1, 0));
        assert_eq!((l.height(), l.height_with_cursor(4)), (1, 2));
        // The cursor on a tab is at its first cell; after it, past the expansion.
        let l = layout("a\tb", 80);
        assert_eq!(l.cursor_pos(1), (0, 1));
        assert_eq!(l.cursor_pos(2), (0, 4));
        // Wide characters: the cursor is at the first cell.
        let l = layout("a世b", 80);
        assert_eq!((l.cursor_pos(1), l.cursor_pos(2)), ((0, 1), (0, 3)));
        assert_eq!(layout("", 5).cursor_pos(0), (0, 0));
    }

    #[test]
    fn margins_shrink_the_text_area() {
        let area = Rect::new(2, 1, 20, 5);
        assert_eq!(Margins::default().text_area(area), area);
        let m = Margins {
            left: 5,
            right: 1,
            prefix: 0,
        };
        assert_eq!(m.text_area(area), Rect::new(7, 1, 14, 5));
        let m = Margins { prefix: 2, ..m };
        assert_eq!(m.text_area(area), Rect::new(9, 1, 12, 5));
        let m = Margins {
            left: 30,
            right: 1,
            prefix: 0,
        };
        assert_eq!(m.text_area(area).width, 0);
    }

    #[test]
    fn index_at_maps_cells_to_graphemes() {
        let l = layout("a世b", 10);
        // a | 世 (2 cells) | b | end
        let got: Vec<usize> = (0..6).map(|c| index_at(&l, 0, c)).collect();
        assert_eq!(got, [0, 1, 1, 2, 3, 3]);
        // Any cell of an expanded tab is the tab.
        let l = layout("a\tb", 10);
        let got: Vec<usize> = (0..7).map(|c| index_at(&l, 0, c)).collect();
        assert_eq!(got, [0, 1, 1, 1, 2, 3, 3]);
        // Past the end of an empty line: its end.
        assert_eq!(index_at(&layout("", 10), 0, 7), 0);
        // Combining marks belong to their base char.
        let l = layout("e\u{301}x", 10);
        assert_eq!(
            (index_at(&l, 0, 0), index_at(&l, 0, 1), index_at(&l, 0, 2)),
            (0, 2, 3)
        );
    }

    #[test]
    fn index_at_on_wrapped_rows() {
        let l = layout("abcdefghij", 4);
        assert_eq!(index_at(&l, 0, 2), 2);
        assert_eq!(index_at(&l, 1, 1), 5);
        // Right of a full middle row: its last grapheme.
        assert_eq!(index_at(&l, 0, 9), 3);
        // Last row: the end of the line right after the text and beyond.
        assert_eq!(index_at(&l, 2, 1), 9);
        assert_eq!(index_at(&l, 2, 2), 10);
        assert_eq!(index_at(&l, 2, 9), 10);
        // A wide grapheme that did not fit left a blank cell: it maps to the last grapheme.
        let l = layout("abc世d", 4);
        assert_eq!(index_at(&l, 0, 3), 2);
        assert_eq!(index_at(&l, 1, 0), 3);
        assert_eq!(index_at(&l, 1, 1), 3);
        assert_eq!(index_at(&l, 1, 2), 4);
        // A full last row has no end cell: right of it is the last grapheme...
        let l = layout("abcd", 4);
        assert_eq!(index_at(&l, 0, 9), 3);
        // ...while the virtual row the cursor needs is the end of the line.
        assert_eq!(index_at(&l, 1, 0), 4);
    }

    fn rows_of(lines: &[usize]) -> Vec<ScreenRow> {
        let mut seen: Vec<ScreenRow> = Vec::new();
        for &line in lines {
            let row = seen.iter().filter(|r| r.line == line).count();
            seen.push(ScreenRow { line, row });
        }
        seen
    }

    #[test]
    fn hit_test_maps_rows_margins_and_overshoot() {
        // Text area at x = 4, y = 1: lines 3 ("abcdefgh", wrapped at 4: two rows), 4 ("xy").
        let texts = ["", "", "", "abcdefgh", "xy"];
        let area = Rect::new(4, 1, 4, 3);
        let rows = rows_of(&[3, 3, 4]);
        let at = |x, y| hit_test(area, &rows, x, y, |line| layout(texts[line], 4));
        let char_hit = |line, i| {
            Some(Hit {
                line,
                place: Place::Char(i),
            })
        };
        assert_eq!(at(4, 1), char_hit(3, 0));
        assert_eq!(at(7, 1), char_hit(3, 3));
        assert_eq!(at(5, 2), char_hit(3, 5), "second row of the wrapped line");
        assert_eq!(
            at(6, 3),
            char_hit(4, 2),
            "right of 'xy' is the end of the line"
        );
        // Right of the text window (the scrollbar column).
        assert_eq!(at(8, 3), char_hit(4, 2));
        assert_eq!(at(8, 1), char_hit(3, 3));
        // Margins give the line only.
        let margin = |line| {
            Some(Hit {
                line,
                place: Place::Margin,
            })
        };
        assert_eq!(at(0, 2), margin(3));
        assert_eq!(at(3, 3), margin(4));
        // Below the last row: the last row; above the first one (a drag): the first row.
        assert_eq!(at(5, 9), char_hit(4, 1));
        assert_eq!(at(0, 9), margin(4));
        assert_eq!(at(5, 0), char_hit(3, 1));
        assert_eq!(hit_test(area, &[], 5, 1, |_| layout("", 4)), None);
    }

    /// Heights of lines for the scroll tests: `heights[i]` rows per line.
    fn scroll(
        current: Scroll,
        heights: &[usize],
        cursor_line: usize,
        cursor_row: usize,
        view: usize,
    ) -> Scroll {
        // A layout whose cursor (index 0) is on `cursor_row`: a line of `cursor_row + 1` rows
        // of width 1 and the cursor at the start of its last row.
        let text = "x".repeat(cursor_row + 1);
        let l = LineLayout::new(text, 1);
        let index = cursor_row;
        let c = CursorLine {
            line: cursor_line,
            index,
            layout: &l,
        };
        scroll_to_cursor(current, &c, view, heights.len(), |i| heights[i])
    }

    #[test]
    fn visible_cursor_does_not_scroll() {
        let h = [1; 20];
        assert_eq!(scroll(Scroll::default(), &h, 4, 0, 5), Scroll::default());
        let at = Scroll { line: 3, row: 0 };
        assert_eq!(scroll(at, &h, 5, 0, 5), at);
    }

    #[test]
    fn cursor_above_scrolls_it_to_the_top() {
        let h = [1; 20];
        let got = scroll(Scroll { line: 10, row: 0 }, &h, 4, 0, 5);
        assert_eq!(got, Scroll { line: 4, row: 0 });
    }

    #[test]
    fn cursor_below_scrolls_it_to_the_bottom() {
        let h = [1; 20];
        assert_eq!(
            scroll(Scroll::default(), &h, 5, 0, 5),
            Scroll { line: 1, row: 0 }
        );
        assert_eq!(
            scroll(Scroll::default(), &h, 19, 0, 5),
            Scroll { line: 15, row: 0 }
        );
    }

    #[test]
    fn wrapped_lines_scroll_by_rows() {
        // Line 0 has 3 rows, then single-row lines. A 4-row view with the cursor on line 2:
        // rows are L0r0 L0r1 L0r2 L1 L2 -> the top must be L0r1.
        let h = [3, 1, 1, 1];
        assert_eq!(
            scroll(Scroll::default(), &h, 2, 0, 4),
            Scroll { line: 0, row: 1 }
        );
        // The cursor on the 3rd row of a 3-row line, in a 2-row view.
        let h = [1, 3];
        assert_eq!(
            scroll(Scroll::default(), &h, 1, 2, 2),
            Scroll { line: 1, row: 1 }
        );
    }

    #[test]
    fn stale_offsets_are_clamped() {
        let h = [1; 3];
        let got = scroll(Scroll { line: 50, row: 4 }, &h, 2, 0, 5);
        assert_eq!(got, Scroll { line: 2, row: 0 });
    }
}
