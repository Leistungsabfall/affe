//! The data model of the paint easter egg: [`Color`], [`Cell`] and the canvas, [`PaintDocument`].
//!
//! This is the `Color`/`Cell` pair of `149165e:src/util/super_important_modules/module3.py`, and the board (`list[list[Cell]]`) as one
//! row-major vector.

/// The palette of the Python `Color` enum, in the declaration order of the enum (the toolbar shows
/// the colours in this order and the new file format stores the index).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Color {
    Black,
    Gray,
    White,
    Brown,
    Red,
    Orange,
    Yellow,
    Green,
    LightBlue,
    Blue,
    Pink,
    Purple,
}

impl Color {
    /// All colours, in palette order.
    pub const ALL: [Color; 12] = [
        Color::Black,
        Color::Gray,
        Color::White,
        Color::Brown,
        Color::Red,
        Color::Orange,
        Color::Yellow,
        Color::Green,
        Color::LightBlue,
        Color::Blue,
        Color::Pink,
        Color::Purple,
    ];

    /// The value of the Python enum member (CSS-like short hex, e.g. `#333`). This is also what
    /// the old pickled files store in `Cell.color`.
    pub fn hex(self) -> &'static str {
        match self {
            Color::Black => "#333",
            Color::Gray => "#888",
            Color::White => "#fff",
            Color::Brown => "#840",
            Color::Red => "#c00",
            Color::Orange => "#f80",
            Color::Yellow => "#fc0",
            Color::Green => "#0c0",
            Color::LightBlue => "#08c",
            Color::Blue => "#00c",
            Color::Pink => "#c0c",
            Color::Purple => "#808",
        }
    }

    /// The colour of the Python enum member with this value, if there is one.
    pub fn from_hex(hex: &str) -> Option<Color> {
        Color::ALL.into_iter().find(|color| color.hex() == hex)
    }

    /// The Python member name, lower-cased (the name of the style class), e.g. `light_blue`.
    pub fn name(self) -> &'static str {
        match self {
            Color::Black => "black",
            Color::Gray => "gray",
            Color::White => "white",
            Color::Brown => "brown",
            Color::Red => "red",
            Color::Orange => "orange",
            Color::Yellow => "yellow",
            Color::Green => "green",
            Color::LightBlue => "light_blue",
            Color::Blue => "blue",
            Color::Pink => "pink",
            Color::Purple => "purple",
        }
    }

    /// The position in [`Color::ALL`].
    pub fn index(self) -> u8 {
        Color::ALL
            .iter()
            .position(|&color| color == self)
            .expect("every colour is in ALL") as u8
    }

    /// The colour at `index` in [`Color::ALL`].
    pub fn from_index(index: u8) -> Option<Color> {
        Color::ALL.get(usize::from(index)).copied()
    }

    /// The 24-bit colour: each digit of the short hex form is doubled (`#c80` is `0xcc8800`).
    pub fn rgb(self) -> (u8, u8, u8) {
        let digits: Vec<u8> = self
            .hex()
            .bytes()
            .skip(1)
            .map(|b| (b as char).to_digit(16).expect("hex digit") as u8 * 17)
            .collect();
        (digits[0], digits[1], digits[2])
    }
}

/// The glyph of a cell that has no character (Python: `Cell.char == ''`). It is the NUL character:
/// not printable, so no key, paste or text file can produce it as a glyph (a NUL in a `.paint.txt`
/// is read as an empty glyph). A cell whose glyph is a space (`' '`) is a different state in the
/// file, but looks the same; [`Cell::is_blank`] treats both alike, as the Python code does.
pub const EMPTY_GLYPH: char = '\0';

/// One cell of the canvas: a background colour and an optional character (Python `Cell`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cell {
    pub color: Color,
    /// The character drawn in the cell, or [`EMPTY_GLYPH`].
    pub glyph: char,
}

impl Cell {
    /// A cell without a glyph (Python `Cell(color)`).
    pub fn new(color: Color) -> Cell {
        Cell {
            color,
            glyph: EMPTY_GLYPH,
        }
    }

    /// A cell with a glyph (Python `Cell(color, char)`).
    pub fn with_glyph(color: Color, glyph: char) -> Cell {
        Cell { color, glyph }
    }

    /// Whether the glyph is empty or a space (`char in ('', ' ')` in Python).
    pub fn is_blank(&self) -> bool {
        self.glyph == EMPTY_GLYPH || self.glyph == ' '
    }
}

impl Default for Cell {
    /// A white cell without a glyph, like a cell of a new canvas.
    fn default() -> Cell {
        Cell::new(Color::White)
    }
}

/// The most cells a canvas may have when it is read from a file (2048 x 2048). A terminal never
/// gets near this; the limit stops hostile files from allocating gigabytes.
pub const MAX_CELLS: usize = 2048 * 2048;

/// The canvas: `width` x `height` cells, row-major in `cells` (`cells.len() == width * height`,
/// both at least 1 for a document that came out of a file or [`PaintDocument::new`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaintDocument {
    pub width: u16,
    pub height: u16,
    pub cells: Vec<Cell>,
}

impl PaintDocument {
    /// A white canvas without glyphs. Both dimensions must be at least 1.
    pub fn new(width: u16, height: u16) -> PaintDocument {
        assert!(width > 0 && height > 0, "a canvas needs at least one cell");
        PaintDocument {
            width,
            height,
            cells: vec![Cell::default(); usize::from(width) * usize::from(height)],
        }
    }

    /// The canvas Python creates for a file that does not exist yet: as wide as the terminal
    /// (rounded up to an even number of columns, so that the 2-wide brush fits), `lines - 7` rows
    /// (`os.get_terminal_size().lines - 5 - 2`), at least one row.
    pub fn blank_for_terminal(columns: u16, lines: u16) -> PaintDocument {
        let columns = columns.clamp(1, u16::MAX - 1);
        let width = columns + columns % 2;
        let height = lines.saturating_sub(7).max(1);
        PaintDocument::new(width, height)
    }

    /// A canvas from row-major cells; `None` if a dimension is 0, the count does not match, or
    /// the canvas has more than [`MAX_CELLS`] cells.
    pub fn from_cells(width: u16, height: u16, cells: Vec<Cell>) -> Option<PaintDocument> {
        let count = usize::from(width) * usize::from(height);
        if width == 0 || height == 0 || count > MAX_CELLS || cells.len() != count {
            return None;
        }
        Some(PaintDocument {
            width,
            height,
            cells,
        })
    }

    /// Whether `(x, y)` is a cell of the canvas.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < i32::from(self.width) && y < i32::from(self.height)
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        self.contains(x, y)
            .then(|| y as usize * usize::from(self.width) + x as usize)
    }

    /// The cell at column `x`, row `y`.
    pub fn cell(&self, x: i32, y: i32) -> Option<&Cell> {
        self.index(x, y).map(|i| &self.cells[i])
    }

    /// The cell at column `x`, row `y`, mutably.
    pub fn cell_mut(&mut self, x: i32, y: i32) -> Option<&mut Cell> {
        self.index(x, y).map(|i| &mut self.cells[i])
    }

    /// Replaces the cell at `(x, y)`; `false` (and no change) if it is outside the canvas.
    pub fn set(&mut self, x: i32, y: i32, cell: Cell) -> bool {
        match self.cell_mut(x, y) {
            Some(slot) => {
                *slot = cell;
                true
            }
            None => false,
        }
    }

    /// The rows, top to bottom.
    pub fn rows(&self) -> impl Iterator<Item = &[Cell]> {
        self.cells.chunks(usize::from(self.width))
    }
}
