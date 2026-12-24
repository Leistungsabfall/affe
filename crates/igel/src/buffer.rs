//! The cell grid that widgets draw into.
//!
//! A [`Buffer`] is a `width × height` grid of [`Cell`]s. Every cell holds one grapheme cluster, its
//! width (1 or more columns, or 0 for the rest of a wide grapheme), an interned [`StyleId`] and a
//! flag marking the *continuation* cells that follow a wide grapheme. The invariants kept by every
//! mutating method are:
//!
//! - a cell of width `w > 1` is always directly followed (in the same row) by `w - 1`
//!   continuation cells, and every continuation cell belongs to such a cell on its left;
//! - a wide grapheme never extends past the last column (there is no room for it, so blanks are
//!   written instead).
//!
//! Writing over any part of a wide grapheme therefore blanks the rest of it, so the terminal never
//! shows part of an emoji.
//!
//! Styles are interned per buffer: [`Buffer::intern_style`] maps a [`Style`] to a 16-bit
//! [`StyleId`] so that a cell does not carry a full `Style`. [`Buffer::clear`] resets the table, so
//! ids are only valid until the buffer is cleared.

use std::collections::HashMap;

use smol_str::SmolStr;

use crate::style::Style;
use crate::text::grapheme_cells;

/// An interned style: an index into the [`Buffer`]'s style table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StyleId(u16);

impl StyleId {
    /// The id of the empty (default) style; valid in every buffer.
    pub const DEFAULT: StyleId = StyleId(0);

    /// Returns the raw table index.
    pub const fn index(self) -> u16 {
        self.0
    }
}

/// A rectangle of cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    /// Leftmost column.
    pub x: u16,
    /// Topmost row.
    pub y: u16,
    /// Number of columns.
    pub width: u16,
    /// Number of rows.
    pub height: u16,
}

impl Rect {
    /// Creates a rectangle.
    pub const fn new(x: u16, y: u16, width: u16, height: u16) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// The overlapping part of two rectangles (possibly empty).
    pub fn intersection(self, other: Rect) -> Rect {
        let x1 = self.x.max(other.x);
        let y1 = self.y.max(other.y);
        let x2 = (u32::from(self.x) + u32::from(self.width))
            .min(u32::from(other.x) + u32::from(other.width));
        let y2 = (u32::from(self.y) + u32::from(self.height))
            .min(u32::from(other.y) + u32::from(other.height));
        Rect {
            x: x1,
            y: y1,
            width: x2.saturating_sub(u32::from(x1)) as u16,
            height: y2.saturating_sub(u32::from(y1)) as u16,
        }
    }
}

/// One terminal cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    grapheme: SmolStr,
    width: u8,
    style: StyleId,
    continuation: bool,
}

impl Cell {
    /// A space with the given style.
    pub fn blank(style: StyleId) -> Cell {
        Cell {
            grapheme: SmolStr::new_inline(" "),
            width: 1,
            style,
            continuation: false,
        }
    }

    fn lead(grapheme: &str, width: u8, style: StyleId) -> Cell {
        Cell {
            grapheme: SmolStr::new(grapheme),
            width,
            style,
            continuation: false,
        }
    }

    fn continuation(style: StyleId) -> Cell {
        Cell {
            grapheme: SmolStr::default(),
            width: 0,
            style,
            continuation: true,
        }
    }

    /// The grapheme cluster shown in this cell (empty for a continuation cell).
    pub fn grapheme(&self) -> &str {
        &self.grapheme
    }

    /// The width of the grapheme: 1 or more, or 0 for a continuation cell.
    pub fn width(&self) -> u8 {
        self.width
    }

    /// The interned style of the cell (resolve it with [`Buffer::style`]).
    pub fn style_id(&self) -> StyleId {
        self.style
    }

    /// Whether this cell is covered by a wide grapheme drawn by a cell on its left.
    pub fn is_wide_continuation(&self) -> bool {
        self.continuation
    }
}

/// Interning table mapping styles to 16-bit ids. Id 0 is always the default style.
#[derive(Debug, Clone)]
struct StyleTable {
    styles: Vec<Style>,
    ids: HashMap<Style, StyleId>,
}

impl StyleTable {
    fn new() -> StyleTable {
        let mut ids = HashMap::new();
        ids.insert(Style::new(), StyleId::DEFAULT);
        StyleTable {
            styles: vec![Style::new()],
            ids,
        }
    }

    fn intern(&mut self, style: Style) -> StyleId {
        if let Some(&id) = self.ids.get(&style) {
            return id;
        }
        // The table is full (65 536 distinct styles in one frame): fall back to the default style.
        let Ok(index) = u16::try_from(self.styles.len()) else {
            return StyleId::DEFAULT;
        };
        let id = StyleId(index);
        self.styles.push(style);
        self.ids.insert(style, id);
        id
    }

    fn reset(&mut self) {
        self.styles.truncate(1);
        self.ids.clear();
        self.ids.insert(Style::new(), StyleId::DEFAULT);
    }
}

/// A grid of cells.
#[derive(Debug, Clone)]
pub struct Buffer {
    width: u16,
    height: u16,
    cells: Vec<Cell>,
    styles: StyleTable,
}

impl Buffer {
    /// Creates a buffer filled with default-styled blanks.
    pub fn new(width: u16, height: u16) -> Buffer {
        Buffer {
            width,
            height,
            cells: vec![Cell::blank(StyleId::DEFAULT); usize::from(width) * usize::from(height)],
            styles: StyleTable::new(),
        }
    }

    /// Number of columns.
    pub fn width(&self) -> u16 {
        self.width
    }

    /// Number of rows.
    pub fn height(&self) -> u16 {
        self.height
    }

    /// The rectangle covering the whole buffer.
    pub fn area(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    fn index(&self, x: u16, y: u16) -> usize {
        usize::from(y) * usize::from(self.width) + usize::from(x)
    }

    /// The cell at `(x, y)`, or `None` when outside the buffer.
    pub fn cell(&self, x: u16, y: u16) -> Option<&Cell> {
        (x < self.width && y < self.height).then(|| &self.cells[self.index(x, y)])
    }

    /// The cells of row `y` (empty when `y` is outside the buffer).
    pub fn row(&self, y: u16) -> &[Cell] {
        if y >= self.height {
            return &[];
        }
        let start = self.index(0, y);
        &self.cells[start..start + usize::from(self.width)]
    }

    /// Interns `style` and returns its id.
    pub fn intern_style(&mut self, style: Style) -> StyleId {
        self.styles.intern(style)
    }

    /// Resolves a style id (ids from another buffer or from before a [`Buffer::clear`] resolve to
    /// the default style).
    pub fn style(&self, id: StyleId) -> Style {
        self.styles
            .styles
            .get(usize::from(id.0))
            .copied()
            .unwrap_or_default()
    }

    /// The resolved style of the cell at `(x, y)` (the default style outside the buffer).
    pub fn style_at(&self, x: u16, y: u16) -> Style {
        self.cell(x, y)
            .map_or_else(Style::new, |c| self.style(c.style))
    }

    /// Resets every cell to a default-styled blank and forgets all interned styles.
    pub fn clear(&mut self) {
        self.cells.fill(Cell::blank(StyleId::DEFAULT));
        self.styles.reset();
    }

    /// Changes the size, keeping the overlapping top-left part. New cells are blank. A wide
    /// grapheme cut by the new right edge is blanked.
    pub fn resize(&mut self, width: u16, height: u16) {
        if width == self.width && height == self.height {
            return;
        }
        let mut cells =
            vec![Cell::blank(StyleId::DEFAULT); usize::from(width) * usize::from(height)];
        let copy_w = usize::from(width.min(self.width));
        for y in 0..usize::from(height.min(self.height)) {
            let src = y * usize::from(self.width);
            let dst = y * usize::from(width);
            cells[dst..dst + copy_w].clone_from_slice(&self.cells[src..src + copy_w]);
            if width < self.width && width > 0 {
                let row = &mut cells[dst..dst + copy_w];
                let lead = row.iter().rposition(|c| !c.continuation).unwrap_or(0);
                if lead + usize::from(row[lead].width) > copy_w {
                    for cell in &mut row[lead..] {
                        *cell = Cell::blank(cell.style);
                    }
                }
            }
        }
        self.width = width;
        self.height = height;
        self.cells = cells;
    }

    /// Fills `rect` (clipped to the buffer) with blanks of `style`.
    pub fn fill(&mut self, rect: Rect, style: Style) {
        let id = self.intern_style(style);
        let rect = rect.intersection(self.area());
        for y in rect.y..rect.y + rect.height {
            for x in rect.x..rect.x + rect.width {
                self.put(x, y, " ", 1, id);
            }
        }
    }

    /// Merges `style` over the style of every cell in `rect` (clipped to the buffer), keeping the
    /// graphemes.
    pub fn patch_style(&mut self, rect: Rect, style: Style) {
        let rect = rect.intersection(self.area());
        for y in rect.y..rect.y + rect.height {
            for x in rect.x..rect.x + rect.width {
                let i = self.index(x, y);
                let merged = self.style(self.cells[i].style).merge(style);
                let id = self.intern_style(merged);
                self.cells[i].style = id;
            }
        }
    }

    /// Writes `text` starting at `(x, y)` and returns the column after the last cell written.
    ///
    /// Output is clipped at the right edge: a wide grapheme that would not fit in the remaining
    /// columns is replaced by blanks up to the edge and writing stops. Zero-width graphemes
    /// (control characters, lone combining marks) are skipped. Nothing is written when `y` is
    /// outside the buffer.
    pub fn set_string(&mut self, x: u16, y: u16, text: &str, style: Style) -> u16 {
        if y >= self.height {
            return x;
        }
        let id = self.intern_style(style);
        let width = usize::from(self.width);
        let mut col = usize::from(x);
        for g in grapheme_cells(text) {
            if col >= width {
                break;
            }
            match g.width {
                0 => {}
                w if col + w > width || w > usize::from(u8::MAX) => {
                    for c in col..width {
                        self.put(c as u16, y, " ", 1, id);
                    }
                    col = width;
                    break;
                }
                w => {
                    self.put(col as u16, y, g.text, w as u8, id);
                    col += w;
                }
            }
        }
        col.min(usize::from(u16::MAX)) as u16
    }

    /// The text of row `y` with trailing blanks removed; continuation cells contribute nothing.
    pub fn row_text(&self, y: u16) -> String {
        let mut line = String::new();
        for cell in self.row(y) {
            line.push_str(cell.grapheme());
        }
        line.truncate(line.trim_end_matches(' ').len());
        line
    }

    /// Writes a grapheme of `width` ≥ 1 at an in-bounds position where it fits, blanking the rest
    /// of any wide graphemes it overwrites.
    fn put(&mut self, x: u16, y: u16, grapheme: &str, width: u8, style: StyleId) {
        for dx in 0..u16::from(width) {
            self.release(x + dx, y);
        }
        let i = self.index(x, y);
        if width > 1 {
            self.cells[i] = Cell::lead(grapheme, width, style);
            for cell in &mut self.cells[i + 1..i + usize::from(width)] {
                *cell = Cell::continuation(style);
            }
        } else if grapheme == " " {
            self.cells[i] = Cell::blank(style);
        } else {
            self.cells[i] = Cell::lead(grapheme, 1, style);
        }
    }

    /// If the cell at `(x, y)` is part of a wide grapheme, blanks all of that grapheme.
    fn release(&mut self, x: u16, y: u16) {
        let row_start = self.index(0, y);
        let i = self.index(x, y);
        let mut lead = i;
        while self.cells[lead].continuation && lead > row_start {
            lead -= 1;
        }
        let w = usize::from(self.cells[lead].width);
        if w <= 1 {
            return;
        }
        let end = (lead + w).min(row_start + usize::from(self.width));
        for cell in &mut self.cells[lead..end] {
            *cell = Cell::blank(cell.style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Color;

    fn red() -> Style {
        Style::new().with_fg(Color::Indexed(1))
    }

    #[test]
    fn new_buffer_is_blank() {
        let buf = Buffer::new(3, 2);
        assert_eq!((buf.width(), buf.height()), (3, 2));
        assert_eq!(buf.cell(2, 1).unwrap().grapheme(), " ");
        assert!(buf.cell(3, 0).is_none());
        assert!(buf.cell(0, 2).is_none());
    }

    #[test]
    fn set_string_writes_and_returns_next_column() {
        let mut buf = Buffer::new(10, 1);
        assert_eq!(buf.set_string(2, 0, "abc", red()), 5);
        assert_eq!(buf.row_text(0), "  abc");
        assert_eq!(buf.style_at(2, 0), red());
        assert_eq!(buf.style_at(1, 0), Style::new());
    }

    #[test]
    fn set_string_clips_at_right_edge_and_ignores_bad_rows() {
        let mut buf = Buffer::new(4, 1);
        assert_eq!(buf.set_string(2, 0, "abcdef", Style::new()), 4);
        assert_eq!(buf.row_text(0), "  ab");
        assert_eq!(buf.set_string(0, 5, "x", Style::new()), 0);
    }

    #[test]
    fn wide_grapheme_takes_two_cells() {
        let mut buf = Buffer::new(6, 1);
        assert_eq!(buf.set_string(1, 0, "世a", Style::new()), 4);
        let lead = buf.cell(1, 0).unwrap();
        assert_eq!((lead.grapheme(), lead.width()), ("世", 2));
        let cont = buf.cell(2, 0).unwrap();
        assert!(cont.is_wide_continuation());
        assert_eq!((cont.grapheme(), cont.width()), ("", 0));
        assert_eq!(buf.row_text(0), " 世a");
    }

    #[test]
    fn wide_grapheme_in_last_column_does_not_overflow() {
        let mut buf = Buffer::new(3, 1);
        assert_eq!(buf.set_string(2, 0, "世", Style::new()), 3);
        assert_eq!(buf.cell(2, 0).unwrap().grapheme(), " ");
        assert_eq!(buf.cell(2, 0).unwrap().width(), 1);
        assert_eq!(buf.row_text(0), "");
    }

    #[test]
    fn overwriting_lead_half_blanks_continuation() {
        let mut buf = Buffer::new(4, 1);
        buf.set_string(0, 0, "世b", Style::new());
        buf.set_string(0, 0, "x", Style::new());
        assert_eq!(buf.row_text(0), "x b");
        assert!(!buf.cell(1, 0).unwrap().is_wide_continuation());
    }

    #[test]
    fn overwriting_continuation_half_blanks_lead() {
        let mut buf = Buffer::new(4, 1);
        buf.set_string(0, 0, "a世", Style::new());
        buf.set_string(2, 0, "x", Style::new());
        assert_eq!(buf.row_text(0), "a x");
        assert_eq!(buf.cell(1, 0).unwrap().width(), 1);
    }

    #[test]
    fn wide_over_wide_straddling_blanks_both_neighbours() {
        let mut buf = Buffer::new(6, 1);
        buf.set_string(0, 0, "世界語", Style::new());
        // Covers the right half of 世, all of 界's lead... and the left half of 語's pair.
        buf.set_string(1, 0, "😀😀", Style::new());
        assert_eq!(buf.row_text(0), " 😀😀");
        assert_invariants(&buf);
    }

    fn assert_invariants(buf: &Buffer) {
        for y in 0..buf.height() {
            let row = buf.row(y);
            let mut x = 0;
            while x < row.len() {
                let w = usize::from(row[x].width()).max(1);
                assert!(!row[x].is_wide_continuation(), "orphan continuation at {x}");
                assert!(x + w <= row.len(), "grapheme at {x} overflows the row");
                assert!(row[x + 1..x + w].iter().all(Cell::is_wide_continuation));
                x += w;
            }
        }
    }

    #[test]
    fn graphemes_wider_than_two_cells() {
        // A rocket with a stray skin-tone modifier is 4 cells wide.
        let rocket = "\u{1F680}\u{1F3FD}";
        let mut buf = Buffer::new(8, 1);
        assert_eq!(buf.set_string(1, 0, &format!("{rocket}a"), red()), 6);
        assert_eq!(buf.cell(1, 0).unwrap().width(), 4);
        assert_invariants(&buf);
        assert_eq!(buf.row_text(0), format!(" {rocket}a"));

        // Overwriting any cell of it blanks all of it, in its own style.
        buf.set_string(3, 0, "x", Style::new());
        assert_eq!(buf.row_text(0), "   x a");
        assert_eq!(buf.style_at(1, 0), red());
        assert_invariants(&buf);

        // It does not fit in the last 3 columns: blanks up to the edge.
        assert_eq!(buf.set_string(5, 0, rocket, Style::new()), 8);
        assert_eq!(buf.row_text(0), "   x");
        assert_invariants(&buf);

        // A resize that cuts it blanks it.
        buf.set_string(3, 0, rocket, Style::new());
        buf.resize(5, 1);
        assert_eq!(buf.row_text(0), "");
        assert_invariants(&buf);
    }

    #[test]
    fn blanked_half_keeps_its_own_style() {
        let mut buf = Buffer::new(4, 1);
        buf.set_string(0, 0, "世", red());
        buf.set_string(0, 0, "x", Style::new());
        assert_eq!(buf.style_at(1, 0), red());
    }

    #[test]
    fn fill_and_patch_style() {
        let mut buf = Buffer::new(4, 2);
        buf.set_string(0, 0, "ab", Style::new());
        buf.fill(Rect::new(1, 0, 10, 1), red());
        assert_eq!(buf.row_text(0), "a");
        assert_eq!(buf.style_at(3, 0), red());
        assert_eq!(buf.style_at(3, 1), Style::new());
        buf.patch_style(Rect::new(0, 0, 2, 1), Style::new().with_bold(true));
        assert_eq!(buf.style_at(0, 0), Style::new().with_bold(true));
        assert_eq!(buf.style_at(1, 0), red().with_bold(true));
    }

    #[test]
    fn resize_keeps_overlap_and_blanks_cut_wide_grapheme() {
        let mut buf = Buffer::new(4, 2);
        buf.set_string(0, 0, "ab世", Style::new());
        buf.resize(3, 1);
        assert_eq!(buf.row_text(0), "ab");
        assert_eq!(buf.cell(2, 0).unwrap().width(), 1);
        buf.resize(5, 3);
        assert_eq!(buf.row_text(0), "ab");
        assert_eq!((buf.width(), buf.height()), (5, 3));
    }

    #[test]
    fn clear_resets_style_table() {
        let mut buf = Buffer::new(2, 1);
        let id = buf.intern_style(red());
        assert_ne!(id, StyleId::DEFAULT);
        assert_eq!(buf.intern_style(red()), id);
        buf.clear();
        assert_eq!(buf.style(id), Style::new());
    }
}
