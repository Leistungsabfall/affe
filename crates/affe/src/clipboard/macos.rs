//! The macOS backend (`149165e:src/clipboards/pb_clipboard.py`): `pbcopy` and `pbpaste`.

use std::io;

use super::{CommandRunner, decode_output};

/// Writes the clipboard with `pbcopy` (the text on stdin as UTF-8).
pub fn write(runner: &dyn CommandRunner, text: &str) -> io::Result<()> {
    runner.write("pbcopy", &[], text.as_bytes())
}

/// Reads the clipboard with `pbpaste`.
pub fn read(runner: &dyn CommandRunner) -> io::Result<String> {
    decode_output(runner.read("pbpaste", &[])?)
}
