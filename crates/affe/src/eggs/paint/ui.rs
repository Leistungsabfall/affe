//! The screen of the paint app: the layout of `149165e:src/util/super_important_modules/module3.py` ([`Geometry`], the hit test for the
//! mouse) and its drawing ([`render`]).
//!
//! ```text
//!  row 0       ` art.paint ` on the status bar (#333)                       | ` Close [x] `
//!  row 1       (blank)
//!  row 2       ` [x] Draw Block `  ` [ ] Fill Area `  ... ` [ ] Text `       (mode buttons)
//!  rows 3..6   the 12 colour swatches, 4 columns each, the current one framed
//!  rows 6..    the canvas (rows 6 to height - 2), top left, clipped; the rest is background
//!  last row    ` Esc = Exit | Ctrl+S = Save | Ctrl+A = Export to ASCII | Scroll = Undo `
//! ```
//!
//! prompt_toolkit divided the top row between the left window (the toolbar) and the right window
//! (`Close`) by turns, one column each, until the right window had its 12 columns. [`Geometry`]
//! computes the same split. A canvas bigger than the window is clipped on the right and at the
//! bottom (Python did not scroll it); a smaller one leaves the background visible.

use std::collections::BTreeMap;

use igel::style::Color as TermColor;
use igel::{Buffer, Rect, Style, grapheme_cells};

use super::app::{Mode, PaintState};
use super::model::Color;

/// The rows of the toolbar (the height of the left window).
pub const TOP_HEIGHT: u16 = 6;
/// The width of the right window: one column of status bar and ` Close [x] `.
pub const CLOSE_WIDTH: u16 = 12;
/// The width of a colour swatch.
pub const SWATCH_WIDTH: u16 = 4;
/// ` Close [x] `.
pub const CLOSE_TEXT: &str = " Close [x] ";
/// The bottom bar.
pub const BOTTOM_TEXT: &str =
    " Esc = Exit | Ctrl+S = Save | Ctrl+A = Export to ASCII | Scroll = Undo";

/// The style dictionary of `149165e:src/util/super_important_modules/module3.py`.
const BACKGROUND: &str = "bg:#444";
const ITEM: &str = "bg:#666 bold";
const BORDER: &str = "#666";
const NO_BORDER: &str = "#444";
const STATUSBAR: &str = "bg:#333";
/// The two colourings of the blinking cursor.
const CURSOR_LIGHT: &str = "#aaa bg:#555";
const CURSOR_DARK: &str = "#555 bg:#aaa";

/// What is under a screen cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// The canvas cell `(x, y)`.
    Canvas(i32, i32),
    /// A mode button.
    Mode(Mode),
    /// A colour swatch.
    Color(Color),
    /// ` Close [x] ` (`first_cell`: the leftmost cell, the status bar cell before the text).
    Close {
        /// Whether this is the first cell of the right window.
        first_cell: bool,
    },
    /// Nothing that reacts.
    None,
}

/// The text of a mode button: ` [x] Draw Block ` (the current mode has the `x`).
pub fn mode_button_text(mode: Mode, current: Mode) -> String {
    format!(
        " [{}] {} ",
        if mode == current { 'x' } else { ' ' },
        mode.label()
    )
}

/// The width of a mode button (it does not depend on the current mode).
fn mode_button_width(mode: Mode) -> u16 {
    mode_button_text(mode, mode).chars().count() as u16
}

/// The first column of each mode button; two blank columns follow each button.
pub fn mode_button_columns() -> [u16; 6] {
    let mut columns = [0; 6];
    let mut x = 0;
    for (column, mode) in columns.iter_mut().zip(Mode::ALL) {
        *column = x;
        x += mode_button_width(mode) + 2;
    }
    columns
}

/// The places on a screen of a given size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// The columns of the screen.
    pub width: u16,
    /// The rows of the screen.
    pub height: u16,
    /// The columns of the toolbar window.
    pub left_width: u16,
    /// The columns of the `Close` window.
    pub right_width: u16,
}

impl Geometry {
    /// The layout for a screen of `width` x `height`.
    pub fn new(width: u16, height: u16) -> Geometry {
        // Both windows grew by one column in turn, the left one first, up to the 12 columns the
        // right one wanted: it ends with half of a narrow screen, rounded down.
        let right_width = CLOSE_WIDTH.min(width / 2);
        Geometry {
            width,
            height,
            left_width: width - right_width,
            right_width,
        }
    }

    /// The canvas window: below the toolbar, above the bottom bar.
    pub fn canvas(&self) -> Rect {
        let rows = self.height.saturating_sub(TOP_HEIGHT + 1);
        Rect::new(0, TOP_HEIGHT.min(self.height), self.width, rows)
    }

    /// What is under the screen cell `(x, y)` for a canvas of `doc_width` x `doc_height`.
    pub fn hit(&self, doc_width: u16, doc_height: u16, x: u16, y: u16) -> Hit {
        if x >= self.width || y >= self.height {
            return Hit::None;
        }
        if y < TOP_HEIGHT {
            if x >= self.left_width {
                return if y == 0 {
                    Hit::Close {
                        first_cell: x == self.left_width,
                    }
                } else {
                    Hit::None
                };
            }
            return match y {
                2 => {
                    let columns = mode_button_columns();
                    Mode::ALL
                        .into_iter()
                        .zip(columns)
                        .find(|&(mode, start)| x >= start && x < start + mode_button_width(mode))
                        .map_or(Hit::None, |(mode, _)| Hit::Mode(mode))
                }
                3..=5 => Color::ALL
                    .get(usize::from(x / SWATCH_WIDTH))
                    .map_or(Hit::None, |&color| Hit::Color(color)),
                _ => Hit::None,
            };
        }
        let canvas = self.canvas();
        let (cx, cy) = (x, y - canvas.y);
        if u32::from(y) < canvas.bottom() && cx < doc_width && cy < doc_height {
            Hit::Canvas(i32::from(cx), i32::from(cy))
        } else {
            Hit::None
        }
    }
}

fn style(text: &str) -> Style {
    Style::parse(text).expect("the paint styles are valid")
}

fn term_color(color: Color) -> TermColor {
    let (r, g, b) = color.rgb();
    TermColor::Rgb(r, g, b)
}

/// Writes `text` at `(x, y)` without leaving `area`.
fn put(buf: &mut Buffer, area: Rect, x: u16, y: u16, text: &str, style: Style) {
    if y < area.y || u32::from(y) >= area.bottom() || x < area.x || u32::from(x) >= area.right() {
        return;
    }
    let room = (area.right() - u32::from(x)) as usize;
    let (mut used, mut end) = (0, 0);
    for g in grapheme_cells(text) {
        if used + g.width > room {
            break;
        }
        used += g.width;
        end += g.text.len();
    }
    buf.set_string(x, y, &text[..end], style);
}

/// The text a canvas cell shows: its glyph, or a blank. A glyph that is not one column wide
/// (possible in a legacy file) is shown as `?`, so that it cannot shift the cells after it.
fn cell_text(glyph: char) -> char {
    if glyph == super::model::EMPTY_GLYPH {
        return ' ';
    }
    let mut buffer = [0; 4];
    if igel::str_width(glyph.encode_utf8(&mut buffer)) == 1 {
        glyph
    } else {
        '?'
    }
}

/// Draws the whole screen into `buf` (`get_statusbar_*` and `Board.get_board_fragments`).
pub fn render(state: &PaintState, buf: &mut Buffer) {
    let geometry = Geometry::new(buf.width(), buf.height());
    let background = style(BACKGROUND);
    let statusbar = style(STATUSBAR);
    let item = background.merge(style(ITEM));
    buf.fill(buf.area(), background);

    render_toolbar(state, buf, &geometry, background, statusbar, item);
    render_canvas(state, buf, &geometry, background);

    // The bottom bar.
    if geometry.height > 0 {
        let y = geometry.height - 1;
        if y >= TOP_HEIGHT {
            buf.fill(Rect::new(0, y, geometry.width, 1), statusbar);
            let text = match state.message() {
                Some(message) => format!(" {message}"),
                None => BOTTOM_TEXT.to_owned(),
            };
            put(buf, buf.area(), 0, y, &text, statusbar);
        }
    }
}

fn render_toolbar(
    state: &PaintState,
    buf: &mut Buffer,
    geometry: &Geometry,
    background: Style,
    statusbar: Style,
    item: Style,
) {
    let left = Rect::new(0, 0, geometry.left_width, TOP_HEIGHT.min(geometry.height));
    // Row 0: the path on the status bar, then the first cell of the right window, then `Close`.
    buf.fill(Rect::new(0, 0, geometry.left_width, 1), statusbar);
    let path = format!(" {} ", state.save_target().display());
    put(buf, left, 0, 0, &path, statusbar);
    let right = Rect::new(
        geometry.left_width,
        0,
        geometry.right_width,
        1.min(geometry.height),
    );
    put(buf, right, right.x, 0, " ", statusbar);
    put(buf, right, right.x + 1, 0, CLOSE_TEXT, item);

    // Row 2: the mode buttons.
    for (mode, column) in Mode::ALL.into_iter().zip(mode_button_columns()) {
        put(
            buf,
            left,
            column,
            2,
            &mode_button_text(mode, state.mode()),
            item,
        );
    }

    // Rows 3 to 5: the swatches; the current colour has a frame.
    let border = |color: Color| {
        background.merge(style(if color == state.color() {
            BORDER
        } else {
            NO_BORDER
        }))
    };
    for (i, color) in Color::ALL.into_iter().enumerate() {
        let x = i as u16 * SWATCH_WIDTH;
        let frame = border(color);
        put(buf, left, x, 3, "▄▄▄▄", frame);
        put(buf, left, x, 4, "█", frame);
        put(
            buf,
            left,
            x + 1,
            4,
            "  ",
            background.with_bg(term_color(color)),
        );
        put(buf, left, x + 3, 4, "█", frame);
        put(buf, left, x, 5, "▀▀▀▀", frame);
    }
}

fn render_canvas(state: &PaintState, buf: &mut Buffer, geometry: &Geometry, background: Style) {
    let area = geometry.canvas();
    let doc = state.document();
    let preview: BTreeMap<(i32, i32), char> = state.preview();
    let white = TermColor::Rgb(255, 255, 255);
    let current = term_color(state.color());
    let cursor = (state.mode() == Mode::Text)
        .then(|| state.cursor())
        .flatten();
    for y in 0..doc.height.min(area.height) {
        for x in 0..doc.width.min(area.width) {
            let cell = doc
                .cell(i32::from(x), i32::from(y))
                .expect("inside the canvas");
            let mut ch = cell_text(cell.glyph);
            let mut cell_style = if ch == ' ' {
                background.with_bg(term_color(cell.color))
            } else {
                background.with_bg(white).with_fg(term_color(cell.color))
            };
            if cursor == Some((i32::from(x), i32::from(y))) {
                cell_style = match state.cursor_phase() {
                    None => background,
                    Some(true) => background.merge(style(CURSOR_LIGHT)),
                    Some(false) => background.merge(style(CURSOR_DARK)),
                };
            }
            if let Some(&glyph) = preview.get(&(i32::from(x), i32::from(y))) {
                ch = glyph;
                cell_style = background.with_bg(white).with_fg(current);
            }
            let mut text = [0; 4];
            buf.set_string(
                area.x + x,
                area.y + y,
                ch.encode_utf8(&mut text),
                cell_style,
            );
        }
    }
}
