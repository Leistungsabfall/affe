//! The real terminal: raw mode, alternate screen, mouse and paste modes, and frame output.
//!
//! [`Terminal::new`] puts the terminal into full-screen mode:
//!
//! - raw mode (via crossterm) and the alternate screen (`?1049`);
//! - mouse reporting with button-event tracking `?1002` and SGR coordinates `?1006` **only**
//!   (crossterm's `EnableMouseCapture` also turns on any-event tracking `?1003`, which floods the
//!   input with motion events, so it is deliberately not used);
//! - bracketed paste `?2004`;
//! - a hidden cursor (the renderer shows it when a frame asks for it).
//!
//! Everything is undone by [`Terminal::leave`], by `Drop`, and by a panic hook installed on first
//! use, so a panic never leaves the user with a broken terminal. Frames are written with a single
//! `write_all` of the bytes produced by [`Renderer`].
//!
//! The [`Backend`] trait is the part of a terminal that widgets and tests need; both [`Terminal`]
//! and [`crate::testing::TestBackend`] implement it.

use std::io::{self, Write};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

use crate::buffer::Buffer;
use crate::render::{RenderOptions, Renderer};

/// Sequences written when entering full-screen mode (after raw mode was enabled).
pub const ENTER_SEQUENCE: &[u8] = b"\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?25l";

/// Sequences written when leaving full-screen mode (before raw mode is disabled): show the cursor,
/// reset attributes, disable paste and mouse modes, leave the alternate screen.
pub const LEAVE_SEQUENCE: &[u8] = b"\x1b[0m\x1b[?25h\x1b[?2004l\x1b[?1006l\x1b[?1002l\x1b[?1049l";

/// What a UI needs from a terminal.
pub trait Backend {
    /// The size in columns and rows.
    fn size(&self) -> io::Result<(u16, u16)>;

    /// Makes the screen show `buffer` with the text cursor at `cursor` (hidden when `None`),
    /// writing only what changed. Identical consecutive frames write nothing.
    fn draw(&mut self, buffer: &Buffer, cursor: Option<(u16, u16)>) -> io::Result<()>;

    /// Forces the next [`Backend::draw`] to clear and redraw the whole screen (use after a resize
    /// or when the screen may have been damaged).
    fn invalidate(&mut self);
}

/// Whether the terminal is currently in full-screen mode (shared with the panic hook).
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether a title was set and must be reset on exit.
static TITLE_SET: AtomicBool = AtomicBool::new(false);
static HOOK: Once = Once::new();

/// Builds the OSC 0 sequence setting the window title; control characters are removed so the title
/// cannot terminate the sequence early or inject other escapes.
pub fn title_sequence(title: &str) -> Vec<u8> {
    let mut seq = b"\x1b]0;".to_vec();
    seq.extend(
        title
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .bytes(),
    );
    seq.push(0x07);
    seq
}

/// Undoes [`Terminal::new`]'s changes if they are still in place. Safe to call repeatedly and from
/// a panic hook; errors are ignored because there is nothing more to do about them.
pub fn restore_terminal() {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut stdout = io::stdout();
    let mut seq = LEAVE_SEQUENCE.to_vec();
    if TITLE_SET.swap(false, Ordering::SeqCst) {
        seq.extend_from_slice(&title_sequence(""));
    }
    let _ = stdout.write_all(&seq);
    let _ = stdout.flush();
    let _ = disable_raw_mode();
}

/// Installs a panic hook that restores the terminal before the previous hook prints the message.
fn install_panic_hook() {
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous(info);
        }));
    });
}

/// The process's terminal in full-screen mode.
#[derive(Debug)]
pub struct Terminal {
    renderer: Renderer,
    out: Vec<u8>,
}

impl Terminal {
    /// Enters full-screen mode with options detected from `COLORTERM` and `TERM`.
    pub fn new() -> io::Result<Terminal> {
        Terminal::with_options(RenderOptions::detect())
    }

    /// Enters full-screen mode with explicit render options.
    ///
    /// Fails (without changing the terminal) when standard input or output is not a terminal.
    pub fn with_options(opts: RenderOptions) -> io::Result<Terminal> {
        install_panic_hook();
        enable_raw_mode()?;
        ACTIVE.store(true, Ordering::SeqCst);
        let mut stdout = io::stdout();
        let entered = stdout
            .write_all(ENTER_SEQUENCE)
            .and_then(|()| stdout.flush());
        if let Err(e) = entered {
            restore_terminal();
            return Err(e);
        }
        Ok(Terminal {
            renderer: Renderer::new(opts),
            out: Vec::with_capacity(16 * 1024),
        })
    }

    /// Sets the window title (OSC 0). The title is reset to empty when the terminal is left.
    pub fn set_title(&mut self, title: &str) -> io::Result<()> {
        TITLE_SET.store(true, Ordering::SeqCst);
        let mut stdout = io::stdout();
        stdout.write_all(&title_sequence(title))?;
        stdout.flush()
    }

    /// Leaves full-screen mode now (also done on drop). Drawing afterwards is not supported.
    pub fn leave(&mut self) {
        restore_terminal();
    }
}

impl Backend for Terminal {
    fn size(&self) -> io::Result<(u16, u16)> {
        crossterm::terminal::size()
    }

    fn draw(&mut self, buffer: &Buffer, cursor: Option<(u16, u16)>) -> io::Result<()> {
        self.out.clear();
        if !self.renderer.render(buffer, cursor, &mut self.out) {
            return Ok(());
        }
        let mut stdout = io::stdout().lock();
        stdout.write_all(&self.out)?;
        stdout.flush()
    }

    fn invalidate(&mut self) {
        self.renderer.invalidate();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        restore_terminal();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_mode_is_1002_and_1006_only() {
        let enter = String::from_utf8(ENTER_SEQUENCE.to_vec()).unwrap();
        assert!(enter.contains("\x1b[?1002h") && enter.contains("\x1b[?1006h"));
        assert!(!enter.contains("?1003"), "any-event tracking must stay off");
        assert!(enter.contains("\x1b[?2004h") && enter.contains("\x1b[?1049h"));
        let leave = String::from_utf8(LEAVE_SEQUENCE.to_vec()).unwrap();
        for seq in [
            "\x1b[?1002l",
            "\x1b[?1006l",
            "\x1b[?2004l",
            "\x1b[?1049l",
            "\x1b[?25h",
        ] {
            assert!(leave.contains(seq), "missing {seq:?}");
        }
        // The alternate screen is left last so the shell's screen is restored cleanly.
        assert!(leave.ends_with("\x1b[?1049l"));
    }

    #[test]
    fn title_sequence_strips_control_characters() {
        assert_eq!(title_sequence("affe"), b"\x1b]0;affe\x07");
        assert_eq!(title_sequence("a\x07b\x1b]x"), b"\x1b]0;ab]x\x07");
        assert_eq!(title_sequence(""), b"\x1b]0;\x07");
    }
}
