//! The X11 backend (`149165e:src/clipboards/x_clipboard.py`): `xclip`.

use std::io;

use super::{CommandRunner, decode_output};

/// Writes the primary selection and then the clipboard selection (`xclip -selection <name>`, the
/// text on stdin as UTF-8), in the order of the Python editor. Stops at the first failing command.
pub fn write(runner: &dyn CommandRunner, text: &str) -> io::Result<()> {
    for selection in ["primary", "clipboard"] {
        runner.write("xclip", &["-selection", selection], text.as_bytes())?;
    }
    Ok(())
}

/// Reads the clipboard selection with `xclip -selection clipboard -o`.
pub fn read(runner: &dyn CommandRunner) -> io::Result<String> {
    decode_output(runner.read("xclip", &["-selection", "clipboard", "-o"])?)
}
