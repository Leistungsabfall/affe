//! The file formats of the paint easter egg.
//!
//! # `.paint`, new versioned format (written by Affe)
//!
//! A bzip2 stream whose content is, with all integers little-endian:
//!
//! | bytes            | content                                                              |
//! |------------------|----------------------------------------------------------------------|
//! | 9                | the magic `AFFEPAINT`                                                |
//! | 1                | the format version, currently `1`                                    |
//! | 2, 2             | `width`, `height` (both at least 1, at most [`MAX_CELLS`] cells)     |
//! | `width*height`   | the colour of each cell, row-major: the index in [`Color::ALL`] (0-11) |
//! | `4*width*height` | the glyph of each cell, row-major: a `u32` code point, 0 = no glyph  |
//!
//! There is nothing after the glyphs. A different version number is reported as such rather than
//! guessed at, so later versions can add fields.
//!
//! # `.paint`, legacy format (written by the Python editor)
//!
//! A bzip2 stream with a Python pickle of `list[list[Cell]]`, see the private `pickle` module. [`decode`]
//! tells the formats apart by the content: the magic means the new format, everything else is
//! read as a legacy pickle.
//!
//! # `.paint.txt`
//!
//! UTF-8 text, one canvas row per line. [`parse_text`] reads it and [`export_text`] writes it
//! (the export of the Python editor, `Ctrl+A`).

use std::fmt;
use std::io::{self, Read, Write};
use std::path::Path;

use bzip2::Compression;
use bzip2::read::BzDecoder;
use bzip2::write::BzEncoder;

use super::draw::BLOCK;
use super::model::{Cell, Color, MAX_CELLS, PaintDocument};
use super::pickle;

/// The first bytes of the decompressed content of a `.paint` file in the new format.
pub const MAGIC: &[u8; 9] = b"AFFEPAINT";
/// The version of the new format this code writes and reads.
pub const VERSION: u8 = 1;
/// The most decompressed bytes accepted (a bzip2 bomb guard); a canvas of the largest allowed
/// size takes 20 bytes per cell in the largest supported encoding, far below this.
const MAX_DECOMPRESSED: u64 = 128 * 1024 * 1024;

/// Why a paint file could not be read.
#[derive(Debug)]
pub enum PaintError {
    /// Reading the file failed.
    Io(io::Error),
    /// The file is not a valid bzip2 stream (or it is cut off, or unreasonably large).
    Compression(String),
    /// The file is in the new format, but damaged.
    Format(String),
    /// The file is in a newer version of the new format than this build understands.
    UnsupportedVersion(u8),
    /// The file is in the legacy (Python pickle) format, and cannot be imported.
    Legacy(String),
    /// A `.paint.txt` that cannot be read.
    Text(String),
}

impl fmt::Display for PaintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PaintError::Io(error) => write!(f, "{error}"),
            PaintError::Compression(detail) => {
                write!(f, "not a valid paint file (bzip2 data expected): {detail}")
            }
            PaintError::Format(detail) => write!(f, "the paint file is damaged: {detail}"),
            PaintError::UnsupportedVersion(version) => write!(
                f,
                "the paint file has format version {version}, \
                 which this version of affe does not understand"
            ),
            PaintError::Legacy(detail) => write!(
                f,
                "cannot import this paint file written by the old affe: {detail}"
            ),
            PaintError::Text(detail) => write!(f, "not a valid .paint.txt: {detail}"),
        }
    }
}

impl std::error::Error for PaintError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PaintError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for PaintError {
    fn from(error: io::Error) -> PaintError {
        PaintError::Io(error)
    }
}

// ---------------------------------------------------------------------------------------------
// `.paint`
// ---------------------------------------------------------------------------------------------

/// The uncompressed bytes of the new format (see the module documentation).
pub fn encode_raw(doc: &PaintDocument) -> Vec<u8> {
    let count = doc.cells.len();
    let mut out = Vec::with_capacity(MAGIC.len() + 5 + 5 * count);
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&doc.width.to_le_bytes());
    out.extend_from_slice(&doc.height.to_le_bytes());
    out.extend(doc.cells.iter().map(|cell| cell.color.index()));
    for cell in &doc.cells {
        out.extend_from_slice(&u32::from(cell.glyph).to_le_bytes());
    }
    out
}

/// A `.paint` file in the new format: [`encode_raw`] compressed with bzip2.
pub fn encode(doc: &PaintDocument) -> Vec<u8> {
    let mut encoder = BzEncoder::new(Vec::new(), Compression::new(6));
    encoder
        .write_all(&encode_raw(doc))
        .expect("writing to a Vec cannot fail");
    encoder.finish().expect("writing to a Vec cannot fail")
}

/// Reads the new format from its uncompressed bytes (`raw` must start with [`MAGIC`]).
pub fn decode_raw(raw: &[u8]) -> Result<PaintDocument, PaintError> {
    let header = MAGIC.len() + 5;
    let damaged = |detail: &str| PaintError::Format(detail.to_owned());
    if raw.len() < header || !raw.starts_with(MAGIC) {
        return Err(damaged("the header is incomplete"));
    }
    let version = raw[MAGIC.len()];
    if version != VERSION {
        return Err(PaintError::UnsupportedVersion(version));
    }
    let at = MAGIC.len() + 1;
    let width = u16::from_le_bytes([raw[at], raw[at + 1]]);
    let height = u16::from_le_bytes([raw[at + 2], raw[at + 3]]);
    let count = usize::from(width) * usize::from(height);
    if width == 0 || height == 0 || count > MAX_CELLS {
        return Err(damaged(&format!(
            "the canvas size {width} x {height} is invalid"
        )));
    }
    if raw.len() != header + 5 * count {
        return Err(damaged(
            "the size of the data does not match the size of the canvas",
        ));
    }
    let (colors, glyphs) = raw[header..].split_at(count);
    let (glyphs, _) = glyphs.as_chunks::<4>();
    let mut cells = Vec::with_capacity(count);
    for (color, glyph) in colors.iter().zip(glyphs) {
        let color = Color::from_index(*color)
            .ok_or_else(|| damaged(&format!("colour index {color} is out of range")))?;
        let code = u32::from_le_bytes(*glyph);
        let glyph = char::from_u32(code)
            .ok_or_else(|| damaged(&format!("{code:#x} is not a Unicode character")))?;
        cells.push(Cell { color, glyph });
    }
    PaintDocument::from_cells(width, height, cells)
        .ok_or_else(|| damaged("the canvas is not valid"))
}

fn decompress(bytes: &[u8]) -> Result<Vec<u8>, PaintError> {
    let mut raw = Vec::new();
    BzDecoder::new(bytes)
        .take(MAX_DECOMPRESSED + 1)
        .read_to_end(&mut raw)
        .map_err(|error| PaintError::Compression(error.to_string()))?;
    if raw.len() as u64 > MAX_DECOMPRESSED {
        return Err(PaintError::Compression(
            "the decompressed data is unreasonably large".to_owned(),
        ));
    }
    Ok(raw)
}

/// Reads the content of a `.paint` file: the new format if the decompressed content starts with
/// the magic, otherwise the legacy pickle of the Python editor.
pub fn decode(bytes: &[u8]) -> Result<PaintDocument, PaintError> {
    let raw = decompress(bytes)?;
    if raw.starts_with(MAGIC) {
        decode_raw(&raw)
    } else {
        pickle::read_board(&raw).map_err(PaintError::Legacy)
    }
}

/// Reads a `.paint` file ([`decode`]).
pub fn load_paint(path: &Path) -> Result<PaintDocument, PaintError> {
    decode(&std::fs::read(path)?)
}

/// Writes `doc` to `path` in the new format, in place like the Python editor.
pub fn save_paint(path: &Path, doc: &PaintDocument) -> io::Result<()> {
    std::fs::write(path, encode(doc))
}

// ---------------------------------------------------------------------------------------------
// `.paint.txt`
// ---------------------------------------------------------------------------------------------

/// The lines of `text` as Python's `readlines()` in text mode sees them: `\n`, `\r\n` and `\r`
/// end a line (universal newlines), the terminators are not included.
fn lines_of(text: &str) -> Vec<Vec<char>> {
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut chars = text.chars().peekable();
    let mut pending = false;
    while let Some(ch) = chars.next() {
        pending = true;
        match ch {
            '\n' => {
                lines.push(std::mem::take(&mut line));
                pending = false;
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                lines.push(std::mem::take(&mut line));
                pending = false;
            }
            _ => line.push(ch),
        }
    }
    if pending {
        lines.push(line);
    }
    lines
}

/// Reads a `.paint.txt` (the code of `read_board_from_file` for text files).
///
/// The canvas has one row per line and one column more than the first line has characters (the
/// last column stays white: Python counted the newline of the first line in the width). A space is
/// a white cell, `█` a black cell, any other character a black cell with that character as the
/// glyph. Rows are cut to the width of the first row and missing characters of shorter rows stay
/// white.
///
/// Differences from Python, which crashes in these cases: text without any line is an error
/// (the caller decides what an empty file means), shorter rows are accepted, and a first line
/// without a final newline keeps its last character.
pub fn parse_text(text: &str) -> Result<PaintDocument, PaintError> {
    let lines = lines_of(text);
    let Some(first) = lines.first() else {
        return Err(PaintError::Text("the file has no lines".to_owned()));
    };
    let too_large = || PaintError::Text("the picture is too large".to_owned());
    let width = u16::try_from(first.len() + 1).map_err(|_| too_large())?;
    let height = u16::try_from(lines.len()).map_err(|_| too_large())?;
    if usize::from(width) * usize::from(height) > MAX_CELLS {
        return Err(too_large());
    }
    let mut doc = PaintDocument::new(width, height);
    for (y, line) in lines.iter().enumerate() {
        for (x, &ch) in line.iter().take(usize::from(width) - 1).enumerate() {
            let cell = match ch {
                BLOCK => Cell::new(Color::Black),
                ' ' => Cell::new(Color::White),
                other => Cell::with_glyph(Color::Black, other),
            };
            doc.set(x as i32, y as i32, cell);
        }
    }
    Ok(doc)
}

/// The text of the export (`Ctrl+A` in the Python editor): the bounding box of all cells that are
/// not blank white, one line per row, a glyph if the cell has one, `█` for other coloured cells
/// and a space for white cells.
///
/// Quirk kept from Python: the box starts at the middle column, so if every non-blank cell is in
/// the right half, the left edge of the box is the middle column, not the left-most cell. A
/// canvas without any content gives the empty text.
pub fn export_text(doc: &PaintDocument) -> String {
    let width = usize::from(doc.width);
    let height = usize::from(doc.height);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (width / 2, height, 0, 0);
    for (y, row) in doc.rows().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            if !cell.is_blank() || cell.color != Color::White {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    let mut out = String::new();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let cell = doc.cell(x as i32, y as i32).expect("inside the canvas");
            out.push(if !cell.is_blank() {
                cell.glyph
            } else if cell.color == Color::White {
                ' '
            } else {
                BLOCK
            });
        }
        out.push('\n');
    }
    out
}

/// Reads a `.paint.txt` file: UTF-8 (invalid bytes are an error, as in Python).
pub fn load_text(path: &Path) -> Result<PaintDocument, PaintError> {
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| PaintError::Text("the file is not valid UTF-8".to_owned()))?;
    parse_text(&text)
}

/// Writes the export of `doc` to `path`.
pub fn save_text(path: &Path, doc: &PaintDocument) -> io::Result<()> {
    std::fs::write(path, export_text(doc))
}
