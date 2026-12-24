//! The Wayland backend (`149165e:src/clipboards/wayland_clipboard.py`): `wl-copy` and `wl-paste` of the
//! `wl-clipboard` package.

use std::io;

use super::{CommandRunner, decode_output};

/// Writes the regular clipboard (`wl-copy`) and then the primary selection (`wl-copy --primary`),
/// the text on stdin as UTF-8. Stops at the first failing command.
pub fn write(runner: &dyn CommandRunner, text: &str) -> io::Result<()> {
    runner.write("wl-copy", &[], text.as_bytes())?;
    runner.write("wl-copy", &["--primary"], text.as_bytes())
}

/// Reads the regular clipboard with `wl-paste --no-newline`.
pub fn read(runner: &dyn CommandRunner) -> io::Result<String> {
    decode_output(runner.read("wl-paste", &["--no-newline"])?)
}
