//! The drawing tools, ported from `149165e:src/util/super_important_modules/module3.py` so that the results are cell for cell the same:
//! Bresenham's line, the 2-wide block brush, flood fill, the three shape tools (line, arrow,
//! rectangle) and the text tool (typing, deleting, pasting).
//!
//! All functions are pure operations on a [`PaintDocument`]; the mouse and keyboard state machine
//! (which keeps `old_xy`, `shape_start`, `shape_end` and the cursor) belongs to the UI.
//!
//! Coordinates are `(x, y)` = (column, row) as `i32`, so that callers can pass a position outside
//! the canvas and get the Python behaviour (see [`brush_stroke`]).

use std::collections::BTreeMap;

use super::model::{Cell, Color, EMPTY_GLYPH, PaintDocument};

pub const BLOCK: char = '█';
pub const VERTICAL_LINE: char = '│';
pub const HORIZONTAL_LINE: char = '─';
pub const ARROW_LEFT: char = '◂';
pub const ARROW_RIGHT: char = '▸';
pub const ARROW_UP: char = '▴';
pub const ARROW_DOWN: char = '▾';
pub const CROSSING_LINES: char = '┼';

/// The integer points of the line from `(x0, y0)` to `(x1, y1)`, both ends included
/// (`bresenham()` of `149165e:src/util/super_important_modules/module3.py`, itself taken from encukou/bresenham).
///
/// Ties are resolved exactly as in Python: a zero difference counts as a negative sign (which
/// does not matter, nothing moves along that axis) and the error term decides on `>= 0`.
pub fn bresenham(x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<(i32, i32)> {
    let (x0, y0, x1, y1) = (i64::from(x0), i64::from(y0), i64::from(x1), i64::from(y1));
    let dx = x1 - x0;
    let dy = y1 - y0;
    let xsign = if dx > 0 { 1 } else { -1 };
    let ysign = if dy > 0 { 1 } else { -1 };
    let mut dx = dx.abs();
    let mut dy = dy.abs();
    let (xx, xy, yx, yy);
    if dx > dy {
        (xx, xy, yx, yy) = (xsign, 0, 0, ysign);
    } else {
        std::mem::swap(&mut dx, &mut dy);
        (xx, xy, yx, yy) = (0, ysign, xsign, 0);
    }
    let mut d = 2 * dy - dx;
    let mut y = 0;
    let mut points = Vec::with_capacity(dx as usize + 1);
    for x in 0..=dx {
        points.push(((x0 + x * xx + y * yx) as i32, (y0 + x * xy + y * yy) as i32));
        if d >= 0 {
            y += 1;
            d -= 2 * dx;
        }
        d += 2 * dy;
    }
    points
}

/// Paints the 2-wide block at `(x, y)`: the cell and its partner in the same pair of columns
/// (`x + 1` for an even `x`, `x - 1` for an odd one), both as glyph-less cells of `color`.
/// Returns `false` at the first cell outside the canvas (the cell itself is set before its
/// partner, so a partner outside leaves the first half painted, like the Python `IndexError`).
fn paint_block(doc: &mut PaintDocument, x: i32, y: i32, color: Color) -> bool {
    let cell = Cell::new(color);
    if !doc.set(x, y, cell) {
        return false;
    }
    let partner = if x.rem_euclid(2) == 0 { x + 1 } else { x - 1 };
    doc.set(partner, y, cell)
}

/// One step of the block brush (`Mode.BLOCK` in `mouse_handler`): paints the 2-wide block along
/// the Bresenham line from `from` (the previous position of a drag, `None` for the first step of
/// a stroke) to `to`, then at `to`.
///
/// Returns `true` if the whole step was painted; the UI then makes `to` the new `old_xy`. On
/// `false` a cell was outside the canvas (the right-most column of a canvas with an odd width
/// has no partner, or the mouse position was off the canvas): the cells painted before that cell
/// stay painted and the UI keeps the old `old_xy`, which is what Python does when it catches the
/// `IndexError`.
pub fn brush_stroke(
    doc: &mut PaintDocument,
    from: Option<(i32, i32)>,
    to: (i32, i32),
    color: Color,
) -> bool {
    if let Some((fx, fy)) = from {
        for (x, y) in bresenham(fx, fy, to.0, to.1) {
            if !paint_block(doc, x, y, color) {
                return false;
            }
        }
    }
    paint_block(doc, to.0, to.1, color)
}

/// Flood fill (`Board.fill_area`): replaces the colour of the 4-connected region of **white**
/// cells that contains `(x, y)` by `color`. Glyphs are not touched (a white cell with a glyph is
/// part of the region and keeps its glyph). Nothing happens if the start cell is not white, if
/// `color` is white, or if `(x, y)` is outside the canvas.
///
/// Python only ever fills white cells: a region of any other colour cannot be re-coloured.
/// The fill is iterative, so a large canvas cannot overflow the stack.
pub fn flood_fill(doc: &mut PaintDocument, x: i32, y: i32, color: Color) {
    if color == Color::White {
        return;
    }
    let mut stack = vec![(x, y)];
    while let Some((x, y)) = stack.pop() {
        match doc.cell_mut(x, y) {
            Some(cell) if cell.color == Color::White => cell.color = color,
            _ => continue,
        }
        stack.push((x - 1, y));
        stack.push((x + 1, y));
        stack.push((x, y + 1));
        stack.push((x, y - 1));
    }
}

/// The shape tools that place line characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Line,
    Arrow,
    Rectangle,
}

/// The cells of a shape: position to the glyph to place there, ordered by position
/// (the dict `{(x, y): char}` of the Python `__get_*_coords`).
pub type ShapeCells = BTreeMap<(i32, i32), char>;

/// The cells of the shape dragged from `start` to `end` in `color`, computed against the current
/// canvas (a line character crossing an existing, different line character becomes `┼`).
/// This is also the live preview while the mouse button is down.
///
/// Empty if `start == end` or if `color` is white (white cannot draw lines). Positions must be on
/// the canvas (they come from the mouse over cells); cells outside count as empty.
pub fn shape_cells(
    doc: &PaintDocument,
    shape: Shape,
    start: (i32, i32),
    end: (i32, i32),
    color: Color,
) -> ShapeCells {
    if start == end || color == Color::White {
        return ShapeCells::new();
    }
    match shape {
        Shape::Rectangle => rectangle_cells(doc, start, end),
        Shape::Arrow => arrow_cells(doc, start, end),
        Shape::Line => line_cells(doc, start, end),
    }
}

/// `__get_result_char`: the glyph for a line cell at `(x, y)`: `temp` unless the canvas already has
/// a line character there that differs from `temp`, then it is `┼`.
fn result_char(doc: &PaintDocument, x: i32, y: i32, temp: char) -> char {
    let existing = doc.cell(x, y).map_or(EMPTY_GLYPH, |cell| cell.glyph);
    let is_line_char = matches!(
        existing,
        VERTICAL_LINE
            | HORIZONTAL_LINE
            | CROSSING_LINES
            | ARROW_LEFT
            | ARROW_RIGHT
            | ARROW_UP
            | ARROW_DOWN
    );
    if is_line_char && existing != temp {
        CROSSING_LINES
    } else {
        temp
    }
}

/// Python's `range(a, b)` with the direction of `b - a` (used as `range(a+1, b)` upwards and
/// `range(a-1, b, -1)` downwards): the values strictly between `a` and `b`, walking from `a`.
fn between(a: i32, b: i32) -> Vec<i32> {
    if a < b {
        (a + 1..b).collect()
    } else {
        (b + 1..a).rev().collect()
    }
}

fn rectangle_cells(doc: &PaintDocument, start: (i32, i32), end: (i32, i32)) -> ShapeCells {
    let (sx, sy) = start;
    let (ex, ey) = end;
    let mut cells = ShapeCells::new();
    for corner in [(sx, sy), (ex, ey), (sx, ey), (ex, sy)] {
        cells.insert(corner, CROSSING_LINES);
    }
    for x in between(sx, ex) {
        cells.insert((x, sy), result_char(doc, x, sy, HORIZONTAL_LINE));
        cells.insert((x, ey), result_char(doc, x, ey, HORIZONTAL_LINE));
    }
    for y in between(sy, ey) {
        cells.insert((sx, y), result_char(doc, sx, y, VERTICAL_LINE));
        cells.insert((ex, y), result_char(doc, ex, y, VERTICAL_LINE));
    }
    cells
}

/// The cells `from, from±1, ...` up to and **excluding** `to` (`range(from, to[, -1])`).
fn up_to(from: i32, to: i32) -> Vec<i32> {
    if from < to {
        (from..to).collect()
    } else {
        (to + 1..=from).rev().collect()
    }
}

/// The cells from `from` to `to`, both included (`range(from, to + 1)` or `range(from, to - 1, -1)`).
fn through(from: i32, to: i32) -> Vec<i32> {
    if from < to {
        (from..=to).collect()
    } else {
        (to..=from).rev().collect()
    }
}

/// Whether a line or arrow runs horizontally: the horizontal distance counts in pairs of columns
/// (a cell is twice as high as wide on the screen in the other direction), `diff_x >= diff_y`.
fn is_horizontal(start: (i32, i32), end: (i32, i32)) -> bool {
    let diff_x = (i64::from(end.0) - i64::from(start.0)).abs() / 2;
    let diff_y = (i64::from(end.1) - i64::from(start.1)).abs();
    diff_x >= diff_y
}

fn arrow_cells(doc: &PaintDocument, start: (i32, i32), end: (i32, i32)) -> ShapeCells {
    let (sx, sy) = start;
    let (ex, ey) = end;
    let mut cells = ShapeCells::new();
    if is_horizontal(start, end) {
        cells.insert((ex, sy), if sx < ex { ARROW_RIGHT } else { ARROW_LEFT });
        for x in up_to(sx, ex) {
            cells.insert((x, sy), result_char(doc, x, sy, HORIZONTAL_LINE));
        }
    } else {
        cells.insert((sx, ey), if sy < ey { ARROW_DOWN } else { ARROW_UP });
        for y in up_to(sy, ey) {
            cells.insert((sx, y), result_char(doc, sx, y, VERTICAL_LINE));
        }
    }
    cells
}

fn line_cells(doc: &PaintDocument, start: (i32, i32), end: (i32, i32)) -> ShapeCells {
    let (sx, sy) = start;
    let (ex, ey) = end;
    let mut cells = ShapeCells::new();
    if is_horizontal(start, end) {
        for x in through(sx, ex) {
            cells.insert((x, sy), result_char(doc, x, sy, HORIZONTAL_LINE));
        }
    } else {
        for y in through(sy, ey) {
            cells.insert((sx, y), result_char(doc, sx, y, VERTICAL_LINE));
        }
    }
    cells
}

/// Places the shape on the canvas (mouse up): every cell becomes `Cell(color, glyph)`.
pub fn apply_shape(doc: &mut PaintDocument, cells: &ShapeCells, color: Color) {
    for (&(x, y), &glyph) in cells {
        doc.set(x, y, Cell::with_glyph(color, glyph));
    }
}

/// The characters the text tool accepts (`PRINTABLE_CHARS` of `149165e:src/util/super_important_modules/module3.py`): Python's
/// `string.printable`, `öäüß` and the box-drawing characters of `tree` with a no-break space.
pub const PRINTABLE_CHARS: &str = concat!(
    "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ",
    "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~ \t\n\r\x0b\x0c",
    "öäüß",
    "│├─└\u{a0}"
);

/// Whether the text tool accepts `ch`: not a whitespace control character (`\t\n\r\v\f`), and its
/// lower-case form is part of [`PRINTABLE_CHARS`] lower-cased (so `Ö` is accepted, `€` is not).
pub fn is_typable(ch: char) -> bool {
    if matches!(ch, '\t' | '\n' | '\r' | '\x0b' | '\x0c') {
        return false;
    }
    let lower: String = ch.to_lowercase().collect();
    PRINTABLE_CHARS.to_lowercase().contains(&lower)
}

/// The text cursor after typing `ch` at `(x, y)`: moves one column right unless it is at the end
/// of the row.
fn advance(doc: &PaintDocument, x: i32, y: i32) -> (i32, i32) {
    if i32::from(doc.width) > x + 1 {
        (x + 1, y)
    } else {
        (x, y)
    }
}

/// Types `ch` at the cursor `(x, y)` (the `add_char` key binding). A space makes the cell white,
/// any other character takes `color`. A no-break space is stored as a plain space (Python: "support
/// for `tree` using nbsp as indentation", so it also makes the cell white). Returns the new cursor position, or `None` (and no change)
/// if the character is not accepted ([`is_typable`]) or the cursor is outside the canvas.
pub fn type_char(
    doc: &mut PaintDocument,
    cursor: (i32, i32),
    ch: char,
    color: Color,
) -> Option<(i32, i32)> {
    if !is_typable(ch) {
        return None;
    }
    let (x, y) = cursor;
    let ch = if ch == '\u{a0}' { ' ' } else { ch };
    let cell_color = if ch == ' ' { Color::White } else { color };
    if !doc.set(x, y, Cell::with_glyph(cell_color, ch)) {
        return None;
    }
    Some(advance(doc, x, y))
}

/// Backspace: clears the cell left of the cursor (empty glyph, white) and moves the cursor there.
/// `None` (and no change) at the first column.
pub fn backspace(doc: &mut PaintDocument, cursor: (i32, i32)) -> Option<(i32, i32)> {
    let (x, y) = cursor;
    if x <= 0 || !doc.set(x - 1, y, Cell::default()) {
        return None;
    }
    Some((x - 1, y))
}

/// Delete: clears the cell under the cursor (empty glyph, white); the cursor stays.
pub fn delete_at(doc: &mut PaintDocument, cursor: (i32, i32)) {
    doc.set(cursor.0, cursor.1, Cell::default());
}

/// Paste in text mode (`__paste`): types the characters one by one from `cursor`. A `\r` or `\n`
/// moves the cursor one row down **in the column where the paste started** (so `\r\n` moves two
/// rows, as in Python); on the last row the paste stops. Characters that are not typable are
/// skipped. Returns the final cursor position.
pub fn paste_text(
    doc: &mut PaintDocument,
    cursor: (i32, i32),
    text: &str,
    color: Color,
) -> (i32, i32) {
    let start_x = cursor.0;
    let mut cursor = cursor;
    for ch in text.chars() {
        if ch == '\r' || ch == '\n' {
            if i32::from(doc.height) > cursor.1 + 1 {
                // Python advances its own copy of `y` here, which equals the cursor row.
                cursor = (start_x, cursor.1 + 1);
            } else {
                break;
            }
        }
        if let Some(next) = type_char(doc, cursor, ch, color) {
            cursor = next;
        }
    }
    cursor
}

/// Cursor movement of the text tool: left (not past column 0), right, up and down (not past the
/// canvas). Returns the unchanged cursor at an edge.
pub fn cursor_left(cursor: (i32, i32)) -> (i32, i32) {
    (if cursor.0 > 0 { cursor.0 - 1 } else { cursor.0 }, cursor.1)
}

/// See [`cursor_left`].
pub fn cursor_right(doc: &PaintDocument, cursor: (i32, i32)) -> (i32, i32) {
    advance(doc, cursor.0, cursor.1)
}

/// See [`cursor_left`].
pub fn cursor_up(cursor: (i32, i32)) -> (i32, i32) {
    (cursor.0, if cursor.1 > 0 { cursor.1 - 1 } else { cursor.1 })
}

/// See [`cursor_left`].
pub fn cursor_down(doc: &PaintDocument, cursor: (i32, i32)) -> (i32, i32) {
    if i32::from(doc.height) > cursor.1 + 1 {
        (cursor.0, cursor.1 + 1)
    } else {
        cursor
    }
}
