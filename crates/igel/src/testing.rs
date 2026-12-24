//! A virtual terminal for tests.
//!
//! [`TestBackend`] implements [`Backend`] without touching a real terminal. It runs the real
//! [`Renderer`], then *interprets the emitted escape sequences* on a virtual screen, so tests see
//! what a terminal would show (and would notice a renderer that emits something wrong). The screen
//! can be read back as text lines, per-cell styles, cursor position, and the exact bytes of every
//! frame are available. The size can be changed to test resize handling.
//!
//! The interpreter understands exactly what the renderer emits (`CUP`, `CUF`, `ED 2`, `SGR`, the
//! `?25` and `?2026` modes) and panics on anything else, so unexpected output fails tests loudly.

use std::io;

use crate::buffer::{Buffer, Cell};
use crate::render::{Attrs, RenderOptions, Renderer};
use crate::style::{Color, Style};
use crate::terminal::Backend;

/// The state of the virtual terminal.
#[derive(Debug)]
struct Screen {
    buf: Buffer,
    /// Cursor column; equal to the width when a write filled the last column (pending wrap).
    x: u16,
    y: u16,
    attrs: Attrs,
    cursor_visible: bool,
    in_sync: bool,
}

impl Screen {
    fn new(width: u16, height: u16) -> Screen {
        Screen {
            buf: Buffer::new(width, height),
            x: 0,
            y: 0,
            attrs: Attrs::DEFAULT,
            cursor_visible: true,
            in_sync: false,
        }
    }

    fn apply(&mut self, bytes: &[u8]) {
        let mut i = 0;
        let mut text_start = 0;
        while i < bytes.len() {
            if bytes[i] != 0x1b {
                i += 1;
                continue;
            }
            self.print(&bytes[text_start..i]);
            i = self.escape(bytes, i);
            text_start = i;
        }
        self.print(&bytes[text_start..]);
        assert!(!self.in_sync, "synchronized output was never ended");
    }

    fn print(&mut self, text: &[u8]) {
        if text.is_empty() {
            return;
        }
        let text = std::str::from_utf8(text).expect("renderer output must be UTF-8");
        assert!(
            !text.chars().any(char::is_control),
            "unexpected control character in {text:?}"
        );
        assert!(
            self.x < self.buf.width(),
            "text written past the end of the line"
        );
        let style = self.attrs.to_style();
        self.x = self.buf.set_string(self.x, self.y, text, style);
    }

    /// Interprets the escape sequence starting at `bytes[at]`; returns the index after it.
    fn escape(&mut self, bytes: &[u8], at: usize) -> usize {
        match bytes.get(at + 1) {
            Some(b'[') => {
                let mut end = at + 2;
                while !(0x40..=0x7e).contains(&bytes[end]) {
                    end += 1;
                }
                let body = std::str::from_utf8(&bytes[at + 2..end]).expect("CSI is ASCII");
                self.csi(body, bytes[end]);
                end + 1
            }
            Some(b']') => {
                let mut end = at + 2;
                while bytes[end] != 0x07 {
                    end += 1;
                }
                end + 1
            }
            other => panic!("unsupported escape sequence: ESC {other:?}"),
        }
    }

    fn csi(&mut self, body: &str, final_byte: u8) {
        if let Some(mode) = body.strip_prefix('?') {
            let on = final_byte == b'h';
            assert!(matches!(final_byte, b'h' | b'l'), "unsupported CSI ?{mode}");
            match mode {
                "25" => self.cursor_visible = on,
                "2026" => {
                    assert_ne!(self.in_sync, on, "unbalanced synchronized output");
                    self.in_sync = on;
                }
                other => panic!("unsupported private mode ?{other}"),
            }
            return;
        }
        let params: Vec<u32> = body.split(';').map(|p| p.parse().unwrap_or(0)).collect();
        let last_col = self.buf.width().saturating_sub(1);
        match final_byte {
            b'H' => {
                let row = params.first().copied().unwrap_or(1).max(1);
                let col = params.get(1).copied().unwrap_or(1).max(1);
                self.y = (row - 1).min(u32::from(self.buf.height().saturating_sub(1))) as u16;
                self.x = (col - 1).min(u32::from(last_col)) as u16;
            }
            b'C' => {
                let n = params.first().copied().unwrap_or(1).max(1);
                // A cursor in the pending-wrap state is really on the last column.
                let from = u32::from(self.x.min(last_col));
                self.x = (from + n).min(u32::from(last_col)) as u16;
            }
            b'J' => {
                assert_eq!(params, [2], "only ED 2 is supported");
                // Erase uses the current background colour; the renderer resets SGR first.
                assert_eq!(self.attrs, Attrs::DEFAULT, "ED with non-default attributes");
                self.buf.clear();
            }
            b'm' => self.sgr(&params),
            other => panic!("unsupported CSI final byte {:?}", other as char),
        }
    }

    fn sgr(&mut self, params: &[u32]) {
        let a = &mut self.attrs;
        let mut i = 0;
        while i < params.len() {
            let p = params[i];
            match p {
                0 => *a = Attrs::DEFAULT,
                1 => a.bold = true,
                3 => a.italic = true,
                4 => a.underline = true,
                7 => a.reverse = true,
                22 => a.bold = false,
                23 => a.italic = false,
                24 => a.underline = false,
                27 => a.reverse = false,
                30..=37 => a.fg = Color::Indexed((p - 30) as u8),
                90..=97 => a.fg = Color::Indexed((p - 90 + 8) as u8),
                40..=47 => a.bg = Color::Indexed((p - 40) as u8),
                100..=107 => a.bg = Color::Indexed((p - 100 + 8) as u8),
                39 => a.fg = Color::Default,
                49 => a.bg = Color::Default,
                38 | 48 => {
                    let (color, used) = match params.get(i + 1) {
                        Some(5) => (Color::Indexed(params[i + 2] as u8), 2),
                        Some(2) => (
                            Color::Rgb(
                                params[i + 2] as u8,
                                params[i + 3] as u8,
                                params[i + 4] as u8,
                            ),
                            4,
                        ),
                        other => panic!("unsupported extended colour {other:?}"),
                    };
                    if p == 38 {
                        a.fg = color;
                    } else {
                        a.bg = color;
                    }
                    i += used;
                }
                other => panic!("unsupported SGR parameter {other}"),
            }
            i += 1;
        }
    }
}

/// A [`Backend`] that renders onto a virtual screen.
#[derive(Debug)]
pub struct TestBackend {
    screen: Screen,
    renderer: Renderer,
    last_output: Vec<u8>,
    total_bytes: usize,
    writes: usize,
}

impl TestBackend {
    /// A true-colour terminal of the given size with italic enabled.
    pub fn new(width: u16, height: u16) -> TestBackend {
        TestBackend::with_options(
            width,
            height,
            RenderOptions::new(crate::style::ColorDepth::TrueColor, false),
        )
    }

    /// A terminal with explicit render options.
    pub fn with_options(width: u16, height: u16, opts: RenderOptions) -> TestBackend {
        TestBackend {
            screen: Screen::new(width, height),
            renderer: Renderer::new(opts),
            last_output: Vec::new(),
            total_bytes: 0,
            writes: 0,
        }
    }

    /// Resizes the virtual terminal. The screen is cleared (real terminals may keep or reflow
    /// content; clearing is the worst case) and the next draw is a full redraw.
    pub fn resize(&mut self, width: u16, height: u16) {
        self.screen = Screen::new(width, height);
        self.renderer.invalidate();
    }

    /// The bytes written by the most recent draw (empty if the last draw wrote nothing).
    pub fn last_output(&self) -> &[u8] {
        &self.last_output
    }

    /// The total number of bytes written so far.
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// The number of draws that actually wrote something (one write each).
    pub fn write_count(&self) -> usize {
        self.writes
    }

    /// The virtual screen as a cell grid.
    pub fn screen(&self) -> &Buffer {
        &self.screen.buf
    }

    /// The text of row `y` without trailing blanks.
    pub fn line(&self, y: u16) -> String {
        self.screen.buf.row_text(y)
    }

    /// All rows as text, without trailing blanks.
    pub fn lines(&self) -> Vec<String> {
        (0..self.screen.buf.height())
            .map(|y| self.line(y))
            .collect()
    }

    /// The cell at `(x, y)`.
    pub fn cell(&self, x: u16, y: u16) -> Option<&Cell> {
        self.screen.buf.cell(x, y)
    }

    /// The style shown at `(x, y)`, after colour quantization and italic suppression: attributes
    /// at their defaults are `None`.
    pub fn style_at(&self, x: u16, y: u16) -> Style {
        self.screen.buf.style_at(x, y)
    }

    /// The visible cursor position, or `None` when the cursor is hidden.
    pub fn cursor(&self) -> Option<(u16, u16)> {
        self.screen.cursor_visible.then(|| {
            (
                self.screen.x.min(self.screen.buf.width().saturating_sub(1)),
                self.screen.y,
            )
        })
    }

    /// Checks that the screen shows exactly `expected` (same graphemes, widths and effective
    /// styles); the error describes the first difference.
    pub fn matches(&self, expected: &Buffer) -> Result<(), String> {
        let screen = &self.screen.buf;
        if (screen.width(), screen.height()) != (expected.width(), expected.height()) {
            return Err(format!(
                "size mismatch: screen {}x{}, expected {}x{}",
                screen.width(),
                screen.height(),
                expected.width(),
                expected.height()
            ));
        }
        let opts = self.renderer.options();
        for y in 0..expected.height() {
            for x in 0..expected.width() {
                let (got, want) = (screen.cell(x, y).unwrap(), expected.cell(x, y).unwrap());
                let got_style = Attrs::resolve(screen.style(got.style_id()), opts);
                let want_style = Attrs::resolve(expected.style(want.style_id()), opts);
                if got.grapheme() != want.grapheme()
                    || got.width() != want.width()
                    || got_style != want_style
                {
                    return Err(format!(
                        "cell ({x}, {y}) differs: screen {:?} w{} {got_style:?}, expected {:?} w{} {want_style:?}",
                        got.grapheme(),
                        got.width(),
                        want.grapheme(),
                        want.width(),
                    ));
                }
            }
        }
        Ok(())
    }
}

impl Backend for TestBackend {
    fn size(&self) -> io::Result<(u16, u16)> {
        Ok((self.screen.buf.width(), self.screen.buf.height()))
    }

    fn draw(&mut self, buffer: &Buffer, cursor: Option<(u16, u16)>) -> io::Result<()> {
        self.last_output.clear();
        if self.renderer.render(buffer, cursor, &mut self.last_output) {
            self.screen.apply(&self.last_output);
            self.total_bytes += self.last_output.len();
            self.writes += 1;
        }
        Ok(())
    }

    fn invalidate(&mut self) {
        self.renderer.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::style::ColorDepth;

    fn draw(tb: &mut TestBackend, buf: &Buffer) {
        tb.draw(buf, None).unwrap();
        tb.matches(buf).unwrap();
    }

    #[test]
    fn first_frame_is_drawn_in_full_then_diffs_only() {
        let mut tb = TestBackend::new(12, 3);
        let mut buf = Buffer::new(12, 3);
        buf.set_string(0, 0, "hello", Style::new());
        buf.set_string(2, 2, "world", Style::new().with_bold(true));
        draw(&mut tb, &buf);
        assert_eq!(tb.lines(), ["hello", "", "  world"]);
        assert_eq!(tb.style_at(2, 2), Style::new().with_bold(true));
        assert!(tb.last_output().starts_with(b"\x1b[?2026h"));
        let first = tb.last_output().len();

        buf.set_string(0, 0, "J", Style::new());
        draw(&mut tb, &buf);
        assert_eq!(tb.line(0), "Jello");
        assert_eq!(tb.last_output(), b"\x1b[?2026h\x1b[1;1HJ\x1b[?2026l");
        assert!(tb.last_output().len() < first);
    }

    #[test]
    fn identical_frame_writes_zero_bytes() {
        let mut tb = TestBackend::new(20, 4);
        let mut buf = Buffer::new(20, 4);
        buf.set_string(
            1,
            1,
            "same 世界 😀",
            Style::new().with_fg(Color::Indexed(2)),
        );
        tb.draw(&buf, Some((3, 1))).unwrap();
        let (bytes, writes) = (tb.total_bytes(), tb.write_count());
        for _ in 0..3 {
            tb.draw(&buf.clone(), Some((3, 1))).unwrap();
            assert!(tb.last_output().is_empty());
        }
        assert_eq!((tb.total_bytes(), tb.write_count()), (bytes, writes));
        assert_eq!(tb.cursor(), Some((3, 1)));
    }

    #[test]
    fn wide_character_overwrite_leaves_no_half_glyph() {
        let mut tb = TestBackend::new(8, 1);
        let mut buf = Buffer::new(8, 1);
        buf.set_string(0, 0, "世界ab", Style::new());
        draw(&mut tb, &buf);
        assert_eq!(tb.line(0), "世界ab");

        // Narrow over the right half of 世, then wide over the right half of 界 and 'a'.
        buf.set_string(1, 0, "x", Style::new());
        buf.set_string(3, 0, "😀", Style::new());
        draw(&mut tb, &buf);
        assert_eq!(tb.line(0), " x 😀b");

        // Wide over two narrow cells, and replacing a wide glyph by narrow ones.
        buf.set_string(0, 0, "世", Style::new());
        buf.set_string(3, 0, "pq", Style::new());
        draw(&mut tb, &buf);
        assert_eq!(tb.line(0), "世 pqb");
    }

    #[test]
    fn wide_character_in_last_column_is_blanked() {
        let mut tb = TestBackend::new(4, 1);
        let mut buf = Buffer::new(4, 1);
        buf.set_string(3, 0, "世", Style::new());
        draw(&mut tb, &buf);
        assert_eq!(tb.line(0), "");
    }

    #[test]
    fn style_continuity_across_runs_and_rows() {
        let mut tb = TestBackend::new(10, 2);
        let mut buf = Buffer::new(10, 2);
        let blue = Style::new().with_fg(Color::Indexed(4)).with_underline(true);
        buf.set_string(0, 0, "abc", blue);
        buf.set_string(3, 0, "def", blue);
        buf.set_string(0, 1, "x", blue);
        draw(&mut tb, &buf);
        let out = String::from_utf8(tb.last_output().to_vec()).unwrap();
        // One SGR for the whole frame: it stays valid over the contiguous run and the row jump.
        assert_eq!(out.matches("\x1b[4;34m").count(), 1, "{out:?}");
        assert_eq!(
            out.matches('m').count(),
            3,
            "initial reset, set once, final reset: {out:?}"
        );
        assert_eq!(tb.style_at(4, 0), blue);
        assert_eq!(tb.style_at(6, 0), Style::new());
    }

    #[test]
    fn styled_blank_cells_are_drawn() {
        let mut tb = TestBackend::new(5, 1);
        let mut buf = Buffer::new(5, 1);
        buf.fill(
            crate::buffer::Rect::new(1, 0, 3, 1),
            Style::new().with_bg(Color::Rgb(1, 2, 3)),
        );
        draw(&mut tb, &buf);
        assert_eq!(tb.style_at(2, 0), Style::new().with_bg(Color::Rgb(1, 2, 3)));
        assert_eq!(tb.style_at(4, 0), Style::new());
    }

    #[test]
    fn ansi256_depth_quantizes_and_screen_suppresses_italic() {
        let opts = RenderOptions::new(ColorDepth::Ansi256, true);
        let mut tb = TestBackend::with_options(4, 1, opts);
        let mut buf = Buffer::new(4, 1);
        buf.set_string(
            0,
            0,
            "ab",
            Style::new()
                .with_fg(Color::Rgb(255, 0, 0))
                .with_italic(true),
        );
        draw(&mut tb, &buf);
        assert_eq!(tb.style_at(0, 0), Style::new().with_fg(Color::Indexed(196)));
        assert!(!String::from_utf8_lossy(tb.last_output()).contains(";3m"));
    }

    #[test]
    fn resize_clears_and_redraws_fully() {
        let mut tb = TestBackend::new(6, 2);
        let mut buf = Buffer::new(6, 2);
        buf.set_string(0, 0, "abc", Style::new());
        draw(&mut tb, &buf);

        tb.resize(8, 3);
        assert_eq!(tb.size().unwrap(), (8, 3));
        assert_eq!(tb.lines(), ["", "", ""]);
        let mut bigger = Buffer::new(8, 3);
        bigger.set_string(0, 0, "abc", Style::new());
        bigger.set_string(0, 2, "end", Style::new());
        draw(&mut tb, &bigger);
        assert_eq!(tb.lines(), ["abc", "", "end"]);

        // Same-size buffer after an explicit invalidate is also fully redrawn.
        tb.resize(8, 3);
        tb.draw(&bigger, None).unwrap();
        assert_eq!(tb.lines(), ["abc", "", "end"]);
    }

    #[test]
    fn invalidate_forces_a_full_redraw() {
        let mut tb = TestBackend::new(6, 1);
        let mut buf = Buffer::new(6, 1);
        buf.set_string(0, 0, "abc", Style::new());
        draw(&mut tb, &buf);
        tb.invalidate();
        tb.draw(&buf, None).unwrap();
        assert!(String::from_utf8_lossy(tb.last_output()).contains("\x1b[2J"));
        assert_eq!(tb.line(0), "abc");
    }

    #[test]
    fn cursor_visibility_and_position() {
        let mut tb = TestBackend::new(6, 2);
        let buf = Buffer::new(6, 2);
        tb.draw(&buf, None).unwrap();
        assert_eq!(tb.cursor(), None);
        tb.draw(&buf, Some((4, 1))).unwrap();
        assert_eq!(tb.cursor(), Some((4, 1)));
        tb.draw(&buf, Some((9, 9))).unwrap();
        assert_eq!(tb.cursor(), None, "out-of-bounds cursor hides it");
    }

    const GLYPHS: &[&str] = &[
        "a",
        "b",
        " ",
        "é",
        "e\u{301}",
        "世",
        "界",
        "😀",
        "👨‍👩‍👧",
        "🇩🇪",
        "─",
    ];

    fn style_strategy() -> impl Strategy<Value = Style> {
        prop_oneof![
            Just(Style::new()),
            Just(Style::new().with_bold(true)),
            Just(Style::new().with_fg(Color::Indexed(1))),
            Just(
                Style::new()
                    .with_fg(Color::Rgb(10, 200, 30))
                    .with_bg(Color::Indexed(4))
            ),
            Just(Style::new().with_italic(true).with_reverse(true)),
            Just(
                Style::new()
                    .with_underline(true)
                    .with_bg(Color::Rgb(9, 9, 9))
            ),
        ]
    }

    fn buffer_strategy(w: u16, h: u16) -> impl Strategy<Value = Buffer> {
        let op = (
            0..w + 1,
            0..h,
            proptest::collection::vec(proptest::sample::select(GLYPHS), 0..8),
            style_strategy(),
        );
        proptest::collection::vec(op, 0..12).prop_map(move |ops| {
            let mut buf = Buffer::new(w, h);
            for (x, y, glyphs, style) in ops {
                buf.set_string(x, y, &glyphs.concat(), style);
            }
            buf
        })
    }

    proptest! {
        /// The diff between any two frames reproduces the second frame on a virtual terminal, and
        /// repeating a frame writes nothing.
        #[test]
        fn diffs_reproduce_the_next_frame(
            frames in proptest::collection::vec(buffer_strategy(9, 4), 1..5),
            truecolor in any::<bool>(),
            suppress in any::<bool>(),
        ) {
            let depth = if truecolor { ColorDepth::TrueColor } else { ColorDepth::Ansi256 };
            let mut tb = TestBackend::with_options(9, 4, RenderOptions::new(depth, suppress));
            for frame in &frames {
                tb.draw(frame, None).unwrap();
                prop_assert_eq!(tb.matches(frame), Ok(()));
                tb.draw(frame, None).unwrap();
                prop_assert!(tb.last_output().is_empty());
            }
        }
    }
}
