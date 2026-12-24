//! The paint easter egg (`149165e:src/util/super_important_modules/module3.py` of the Python editor): `affe art.paint` (or `art.paint.txt`)
//! shows a canvas instead of the text editor.
//!
//! Part A of Task 24 is the headless part, part B the terminal UI:
//!
//! - [`model`]: [`Color`], [`Cell`] and the canvas [`PaintDocument`].
//! - [`draw`]: the tools: Bresenham, the 2-wide block brush, flood fill, line, arrow, rectangle
//!   and the text tool, as pure functions on a document.
//! - [`mod@format`]: the file formats: the new versioned bzip2 format, `.paint.txt`, and the import of
//!   the pickles of the Python editor (the reader is the private `pickle` module).
//! - [`app`]: the state machine of the tools and keys ([`PaintState`]) and the igel application
//!   ([`PaintApp`]).
//! - [`ui`]: the layout, the hit test of the mouse and the drawing of the screen.
//! - [`load_for_startup`]: reading the file before the terminal is touched, so that a file that
//!   cannot be read never shows an empty canvas (Requirement 3.5).
//!
//! # When it is shown
//!
//! Python tested whether the reversed path starts with `tniap.` or `txt.tniap.`, i.e. whether the
//! path ends in `.paint` or `.paint.txt` (case-sensitive): [`is_paint_path`].
//!
//! # Undo
//!
//! Python's undo is a single level: `backup()` copies the board before a stroke, a fill, a shape
//! or a text edit starts, and a scroll event restores that copy (restoring twice gives the same
//! board; there is no redo). The Rust UI can keep a `PaintDocument` clone for the same effect.
//!
//! # Saving
//!
//! `Ctrl+S` writes the canvas to the file ([`save_path`]): a `.paint.txt` that was opened is saved
//! to the same name without `.txt`, as a `.paint` file (Python rebinds the path when it reads a
//! text file, so it never overwrites the text). `Ctrl+A` saves and then writes the text export
//! to the saved path plus `.txt` ([`export_path`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub mod app;
pub mod draw;
pub mod format;
pub mod model;
mod pickle;
pub mod ui;

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod tests;

pub use app::{Mode, PaintApp, PaintState, Pointer};
pub use format::PaintError;
pub use model::{Cell, Color, PaintDocument};

/// Whether `path` opens the paint easter egg: it ends with `.paint` or `.paint.txt`.
pub fn is_paint_path(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    bytes.ends_with(b".paint") || bytes.ends_with(b".paint.txt")
}

/// Whether `path` is a text canvas (`.paint.txt`) rather than a `.paint` file.
fn is_text_path(path: &Path) -> bool {
    !path.as_os_str().as_encoded_bytes().ends_with(b".paint")
}

/// The file a document that was opened from `path` is saved to: `path`, except that `.paint.txt`
/// becomes `.paint`.
pub fn save_path(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|extension| extension == "txt") {
        path.with_extension("")
    } else {
        path.to_path_buf()
    }
}

/// The file the text export of a document saved to `saved` is written to: `saved` plus `.txt`.
pub fn export_path(saved: &Path) -> PathBuf {
    let mut os = saved.as_os_str().to_owned();
    os.push(".txt");
    PathBuf::from(os)
}

/// Reads the canvas for `path` at startup, **before** the terminal is initialised.
///
/// - A path that does not exist, or an empty file, gives a blank canvas the size of the terminal
///   ([`PaintDocument::blank_for_terminal`]). (An empty file made Python crash; opening a file
///   made with `touch` is more useful.)
/// - A `.paint.txt` is read as text ([`format::parse_text`]).
/// - A `.paint` is read in the new format or, if it is not in it, imported from the legacy pickle
///   format ([`format::decode`]).
///
/// An error is a file that exists but cannot be read; the caller must print it (naming the file)
/// and exit with status 1 without starting the UI (Requirement 3.5).
pub fn load_for_startup(path: &Path) -> Result<PaintDocument, PaintError> {
    let (columns, lines) = crossterm::terminal::size().unwrap_or((80, 24));
    load_with_size(path, columns, lines)
}

/// [`load_for_startup`] with the terminal size given (columns and lines).
pub fn load_with_size(path: &Path, columns: u16, lines: u16) -> Result<PaintDocument, PaintError> {
    let blank = || PaintDocument::blank_for_terminal(columns, lines);
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(blank()),
        Err(error) => return Err(PaintError::Io(error)),
    };
    if bytes.is_empty() {
        return Ok(blank());
    }
    if is_text_path(path) {
        let text = String::from_utf8(bytes)
            .map_err(|_| PaintError::Text("the file is not valid UTF-8".to_owned()))?;
        format::parse_text(&text)
    } else {
        format::decode(&bytes)
    }
}
