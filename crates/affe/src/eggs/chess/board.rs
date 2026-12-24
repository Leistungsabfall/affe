//! The board widget: draws the squares and the pieces and turns mouse positions into squares.
//!
//! The geometry is that of `Board` in `149165e:src/util/super_important_modules/module2.py`, in cells relative to the top left of the
//! widget (the first row is blank, as Python's first line of the window):
//!
//! ```text
//!  row 0       (blank)
//!  rows 1..25  8 ranks of 3 rows; the rank number is in column 1 of the middle row
//!              columns 4..60: 8 files of 7 columns, `"   " + piece + "   "` in the middle row
//!  row 25      (blank)
//!  row 26      the file letters A..H, centred under the squares (column 7 + 7 * file)
//!  row 28      the message ("You won"), from column 2
//! ```

use igel::{
    Buffer, EventCtx, EventResult, InputEvent, MouseButton, MouseKind, Rect, RenderCtx, Widget,
};

use super::game::{BoardInput, Cell, Highlight};
use super::ui::{ChessMsg, put};

/// The columns of the board window (`Window(width=64)`).
pub const BOARD_WIDTH: u16 = 64;
/// The columns left of the first file (`initial_offset_x`).
pub const OFFSET_X: i32 = 4;
/// The rows above the first rank (`initial_offset_y`).
pub const OFFSET_Y: i32 = 1;
/// The columns of a square (`tile_size_x`).
pub const TILE_W: i32 = 7;
/// The rows of a square (`tile_size_y`).
pub const TILE_H: i32 = 3;
/// The row of the file letters.
pub const LETTERS_ROW: u16 = 26;
/// The row of the message.
pub const MESSAGE_ROW: u16 = 28;

/// The square at `(x, y)`, cells relative to the top left of the board widget; `None` beside the
/// board (Python's `get_current_piece_pos`, which also gave positions outside of it).
pub fn cell_at(x: i32, y: i32) -> Option<Cell> {
    let (cx, cy) = (x - OFFSET_X, y - OFFSET_Y);
    if cx < 0 || cy < 0 {
        return None;
    }
    Cell::new(cx / TILE_W, cy / TILE_H)
}

/// The top left of `cell` relative to the widget.
pub fn cell_origin(cell: Cell) -> (u16, u16) {
    (
        (OFFSET_X + i32::from(cell.col) * TILE_W) as u16,
        (OFFSET_Y + i32::from(cell.row) * TILE_H) as u16,
    )
}

/// The glyph of a piece letter (upper or lower case; both colours use the same, filled, glyph and
/// are told apart by the colour as in Python). `None` for an empty square.
pub fn piece_glyph(piece: u8) -> Option<char> {
    match piece.to_ascii_lowercase() {
        b'r' => Some('♜'),
        b'n' => Some('♞'),
        b'b' => Some('♝'),
        b'q' => Some('♛'),
        b'k' => Some('♚'),
        b'p' => Some('♟'),
        _ => None,
    }
}

/// What the board shows.
#[derive(Debug, Clone, Default)]
pub struct BoardView {
    /// The pieces, row 0 on top: upper case for White, lower case for Black, anything else empty.
    pub rows: [[u8; 8]; 8],
    /// The engine's last move.
    pub last_move: Option<(Cell, Cell)>,
    /// The selected square or the one under the dragged piece.
    pub highlight: Option<Highlight>,
    /// The text below the board.
    pub message: &'static str,
}

impl BoardView {
    /// The style classes of the square `cell`, as in `Board.get_board`: the highlight, else the
    /// engine's last move, else the plain colour; plus the colour of the piece.
    pub fn square_style(&self, cell: Cell) -> String {
        let mut style = match self.highlight {
            Some(Highlight::Click(c)) if c == cell => "class:piece-style-click",
            Some(Highlight::Drag(c)) if c == cell => "class:piece-style-drag",
            _ => {
                let opponent = self
                    .last_move
                    .is_some_and(|(from, to)| from == cell || to == cell);
                match (opponent, cell.is_dark()) {
                    (true, true) => "class:piece-style-opponent-dark",
                    (true, false) => "class:piece-style-opponent-light",
                    (false, true) => "class:piece-style-dark",
                    (false, false) => "class:piece-style-light",
                }
            }
        }
        .to_owned();
        let piece = self.rows[usize::from(cell.row)][usize::from(cell.col)];
        if piece.is_ascii_lowercase() {
            style.push_str(" class:black");
        } else if piece.is_ascii_uppercase() {
            style.push_str(" class:white");
        }
        style
    }

    /// The three rows of text of a square: blanks, the piece between three blanks on each side,
    /// blanks.
    pub fn square_text(&self, cell: Cell) -> [String; 3] {
        let piece = self.rows[usize::from(cell.row)][usize::from(cell.col)];
        let glyph = piece_glyph(piece).unwrap_or(' ');
        [
            " ".repeat(TILE_W as usize),
            format!("   {glyph}   "),
            " ".repeat(TILE_W as usize),
        ]
    }
}

/// The board.
#[derive(Debug, Default)]
pub struct BoardWidget {
    view: BoardView,
}

impl BoardWidget {
    /// Replaces what the board shows.
    pub fn set_view(&mut self, view: BoardView) {
        self.view = view;
    }

    /// What the board shows.
    pub fn view(&self) -> &BoardView {
        &self.view
    }
}

impl Widget<ChessMsg> for BoardWidget {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        if area.is_empty() {
            return;
        }
        let background = ctx.style("class:background");
        buf.fill(area, background);
        let at = |x: u16, y: u16| (area.x.saturating_add(x), area.y.saturating_add(y));

        for row in 0..8u8 {
            let (x, y) = at(1, (OFFSET_Y + i32::from(row) * TILE_H + 1) as u16);
            put(buf, area, x, y, &(8 - row).to_string(), background);
            for col in 0..8u8 {
                let cell = Cell { col, row };
                let style = ctx.style(&self.view.square_style(cell));
                let (ox, oy) = cell_origin(cell);
                for (i, text) in self.view.square_text(cell).iter().enumerate() {
                    let (x, y) = at(ox, oy + i as u16);
                    put(buf, area, x, y, text, style);
                }
            }
        }
        for (file, letter) in "ABCDEFGH".chars().enumerate() {
            let (x, y) = at(7 + 7 * file as u16, LETTERS_ROW);
            put(buf, area, x, y, &letter.to_string(), background);
        }
        if !self.view.message.is_empty() {
            let (x, y) = at(2, MESSAGE_ROW);
            put(buf, area, x, y, self.view.message, background);
        }
    }

    fn handle_event(
        &mut self,
        event: &InputEvent,
        ctx: &mut EventCtx<'_, ChessMsg>,
    ) -> EventResult {
        let InputEvent::Mouse(mouse) = event else {
            return EventResult::Ignored;
        };
        let area = ctx.area();
        let cell = cell_at(
            i32::from(mouse.x) - i32::from(area.x),
            i32::from(mouse.y) - i32::from(area.y),
        );
        let input = match mouse.kind {
            MouseKind::Down(MouseButton::Left) => BoardInput::Down(cell),
            MouseKind::Drag(MouseButton::Left) => BoardInput::Drag(cell),
            MouseKind::Up(MouseButton::Left) => BoardInput::Up(cell),
            _ => return EventResult::Ignored,
        };
        ctx.emit(ChessMsg::Board(input));
        EventResult::Handled
    }
}
