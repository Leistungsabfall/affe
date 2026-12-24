//! The diff renderer: turns the difference between two [`Buffer`]s into terminal escape sequences.
//!
//! [`diff`] is a pure function that appends bytes to a `Vec<u8>`; [`Renderer`] wraps it with the
//! previous-frame bookkeeping, cursor placement and synchronized output (DEC mode 2026). The caller
//! writes the produced bytes to the terminal with a single `write_all`.
//!
//! Output is kept small:
//!
//! - only cells that differ from the previous frame are written;
//! - the cursor is moved only when the next changed cell does not directly follow the previous one
//!   (relative `CUF` on the same row, absolute `CUP` otherwise);
//! - SGR sequences carry only the attributes that change between consecutive cells;
//! - an identical frame produces **zero bytes**, not even the synchronized-output wrapper.
//!
//! The cursor position is treated as unknown (and an absolute `CUP` is sent before the next cell)
//! after every wide grapheme, emoji or multi-code-point cluster and after writing in the last
//! column, so terminals that draw emoji narrower or wider than expected cannot misalign the rest
//! of the line.

use std::io::Write;

use crate::buffer::{Buffer, Cell};
use crate::style::{Color, ColorDepth, Style};
use crate::text::width_may_vary;

/// Start of synchronized output (DEC private mode 2026).
pub const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
/// End of synchronized output.
pub const SYNC_END: &[u8] = b"\x1b[?2026l";

/// How styles are turned into escape sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOptions {
    /// Whether 24-bit colours are sent as-is or quantized to the 256-colour palette.
    pub color_depth: ColorDepth,
    /// Never emit italic (GNU screen renders it as reverse video).
    pub suppress_italic: bool,
}

impl RenderOptions {
    /// Options from explicit values.
    pub fn new(color_depth: ColorDepth, suppress_italic: bool) -> RenderOptions {
        RenderOptions {
            color_depth,
            suppress_italic,
        }
    }

    /// Options detected from the `COLORTERM` and `TERM` environment variables.
    pub fn detect() -> RenderOptions {
        RenderOptions {
            color_depth: ColorDepth::detect(),
            suppress_italic: suppress_italic_for_term(std::env::var("TERM").ok().as_deref()),
        }
    }
}

/// Italic is suppressed when `TERM` starts with `screen` (`screen`, `screen-256color`, …).
pub fn suppress_italic_for_term(term: Option<&str>) -> bool {
    term.is_some_and(|t| t.starts_with("screen"))
}

/// A fully resolved style: what the terminal state looks like once the SGR sequences were applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attrs {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub italic: bool,
    pub reverse: bool,
    pub underline: bool,
}

impl Attrs {
    pub const DEFAULT: Attrs = Attrs {
        fg: Color::Default,
        bg: Color::Default,
        bold: false,
        italic: false,
        reverse: false,
        underline: false,
    };

    pub fn resolve(style: Style, opts: &RenderOptions) -> Attrs {
        Attrs {
            fg: style
                .fg
                .unwrap_or(Color::Default)
                .quantize(opts.color_depth),
            bg: style
                .bg
                .unwrap_or(Color::Default)
                .quantize(opts.color_depth),
            bold: style.bold.unwrap_or(false),
            italic: style.italic.unwrap_or(false) && !opts.suppress_italic,
            reverse: style.reverse.unwrap_or(false),
            underline: style.underline.unwrap_or(false),
        }
    }

    /// The equivalent partial style (attributes at their defaults are `None`).
    pub fn to_style(self) -> Style {
        let mut style = Style::new();
        if self.fg != Color::Default {
            style = style.with_fg(self.fg);
        }
        if self.bg != Color::Default {
            style = style.with_bg(self.bg);
        }
        if self.bold {
            style = style.with_bold(true);
        }
        if self.italic {
            style = style.with_italic(true);
        }
        if self.reverse {
            style = style.with_reverse(true);
        }
        if self.underline {
            style = style.with_underline(true);
        }
        style
    }
}

/// Appends the SGR sequence that moves the terminal from state `from` to state `to` (nothing when
/// they are equal).
fn write_sgr(out: &mut Vec<u8>, from: &Attrs, to: &Attrs) {
    if from == to {
        return;
    }
    let start = out.len();
    out.extend_from_slice(b"\x1b[");
    let mut first = true;
    let mut param = |out: &mut Vec<u8>, text: &str| {
        if !first {
            out.push(b';');
        }
        first = false;
        out.extend_from_slice(text.as_bytes());
    };
    for (old, new, on, off) in [
        (from.bold, to.bold, "1", "22"),
        (from.italic, to.italic, "3", "23"),
        (from.underline, to.underline, "4", "24"),
        (from.reverse, to.reverse, "7", "27"),
    ] {
        if old != new {
            param(out, if new { on } else { off });
        }
    }
    if from.fg != to.fg {
        param(out, &color_params(to.fg, false));
    }
    if from.bg != to.bg {
        param(out, &color_params(to.bg, true));
    }
    out.push(b'm');
    debug_assert!(out.len() > start + 2);
}

fn color_params(color: Color, background: bool) -> String {
    let base = if background { 40 } else { 30 };
    match color {
        Color::Default => (base + 9).to_string(),
        Color::Indexed(n @ 0..=7) => (base + u16::from(n)).to_string(),
        Color::Indexed(n @ 8..=15) => (base + 60 + u16::from(n - 8)).to_string(),
        Color::Indexed(n) => format!("{};5;{n}", base + 8),
        Color::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", base + 8),
    }
}

/// Moves the cursor to `(x, y)` (0-based), using the shortest sequence given the known position.
fn move_to(out: &mut Vec<u8>, known: Option<(u16, u16)>, x: u16, y: u16) {
    match known {
        Some((cx, cy)) if cy == y && cx < x => {
            let n = x - cx;
            if n == 1 {
                out.extend_from_slice(b"\x1b[C");
            } else {
                // Writing to a Vec cannot fail.
                let _ = write!(out, "\x1b[{n}C");
            }
        }
        _ => {
            let _ = write!(out, "\x1b[{};{}H", y + 1, x + 1);
        }
    }
}

/// Everything needed to compare a cell of the previous frame with one of the next frame.
struct Side<'a> {
    buf: Option<&'a Buffer>,
}

impl Side<'_> {
    /// `None` stands for the blank, default-styled screen that follows a full clear.
    fn cell_eq(&self, other: &Buffer, x: u16, y: u16, opts: &RenderOptions) -> bool {
        let new = other.cell(x, y).expect("in bounds");
        let new_style = other.style(new.style_id());
        match self.buf {
            Some(prev) => {
                let old = prev.cell(x, y).expect("same size");
                if old.grapheme() != new.grapheme() || old.width() != new.width() {
                    return false;
                }
                let old_style = prev.style(old.style_id());
                old_style == new_style
                    || Attrs::resolve(old_style, opts) == Attrs::resolve(new_style, opts)
            }
            None => {
                new.grapheme() == " "
                    && new.width() == 1
                    && (new_style == Style::new()
                        || Attrs::resolve(new_style, opts) == Attrs::DEFAULT)
            }
        }
    }
}

/// Appends the escape sequences that turn a screen showing `prev` into one showing `next`, and
/// returns whether anything was written.
///
/// When `prev` is `None` or has a different size, the screen is cleared and everything that is not
/// a default-styled blank is drawn. The output is not wrapped in synchronized output and does not
/// touch the cursor visibility; the terminal's SGR state is reset at the start and (if needed) at
/// the end. [`Renderer`] adds the wrapper and cursor handling.
pub fn diff(prev: Option<&Buffer>, next: &Buffer, opts: &RenderOptions, out: &mut Vec<u8>) -> bool {
    let start = out.len();
    let prev = prev.filter(|p| p.width() == next.width() && p.height() == next.height());
    let side = Side { buf: prev };
    if prev.is_none() {
        out.extend_from_slice(b"\x1b[0m\x1b[2J");
    }
    let body_start = out.len();

    let mut state = Attrs::DEFAULT;
    // Where the terminal cursor is, when known.
    let mut cursor: Option<(u16, u16)> = None;
    let width = next.width();

    for y in 0..next.height() {
        // The lead of the last wide grapheme redrawn for a changed continuation cell of this row.
        let mut redrawn_lead = None;
        for x in 0..width {
            let cell = next.cell(x, y).expect("in bounds");
            let changed = !side.cell_eq(next, x, y, opts);
            if !changed {
                continue;
            }
            let draw_x = if cell.is_wide_continuation() {
                // Part of a wide grapheme changed but the grapheme itself looks the same as before:
                // redraw the whole grapheme from its lead cell (once).
                let mut lead = x;
                while lead > 0
                    && next
                        .cell(lead, y)
                        .expect("in bounds")
                        .is_wide_continuation()
                {
                    lead -= 1;
                }
                if lead < x && side.cell_eq(next, lead, y, opts) && redrawn_lead != Some(lead) {
                    redrawn_lead = Some(lead);
                    lead
                } else {
                    continue;
                }
            } else {
                x
            };
            let lead = next.cell(draw_x, y).expect("in bounds");
            emit_cell(
                out,
                &mut state,
                &mut cursor,
                next,
                lead,
                draw_x,
                y,
                width,
                opts,
            );
        }
    }

    if out.len() == body_start && prev.is_some() {
        out.truncate(start);
        return false;
    }
    if state != Attrs::DEFAULT {
        out.extend_from_slice(b"\x1b[0m");
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn emit_cell(
    out: &mut Vec<u8>,
    state: &mut Attrs,
    cursor: &mut Option<(u16, u16)>,
    buf: &Buffer,
    cell: &Cell,
    x: u16,
    y: u16,
    width: u16,
    opts: &RenderOptions,
) {
    if *cursor != Some((x, y)) {
        move_to(out, *cursor, x, y);
    }
    let attrs = Attrs::resolve(buf.style(cell.style_id()), opts);
    write_sgr(out, state, &attrs);
    *state = attrs;
    let uncertain = width_may_vary(cell.grapheme());
    if uncertain {
        // Paint the cells with the background first: a terminal that draws the cluster narrower
        // than expected leaves the rest of them untouched instead of showing its default colour.
        for _ in 0..cell.width() {
            out.push(b' ');
        }
        move_to(out, None, x, y);
    }
    out.extend_from_slice(cell.grapheme().as_bytes());
    // After a wide grapheme or an emoji / multi-code-point cluster (terminals disagree on their
    // width) and after the last column (pending-wrap state) the real cursor position is
    // uncertain: force an absolute move next.
    let next_x = x + u16::from(cell.width());
    *cursor = if cell.width() >= 2 || next_x >= width || uncertain {
        None
    } else {
        Some((next_x, y))
    };
}

/// Frame-to-frame renderer: remembers the previous frame and cursor state.
#[derive(Debug)]
pub struct Renderer {
    opts: RenderOptions,
    prev: Option<Buffer>,
    /// Last cursor position sent (`None` when hidden or unknown).
    cursor: Option<(u16, u16)>,
    /// Whether the cursor is currently shown (`None` when unknown).
    cursor_visible: Option<bool>,
}

impl Renderer {
    /// Creates a renderer; the first frame is drawn in full.
    pub fn new(opts: RenderOptions) -> Renderer {
        Renderer {
            opts,
            prev: None,
            cursor: None,
            cursor_visible: None,
        }
    }

    /// The options in use.
    pub fn options(&self) -> &RenderOptions {
        &self.opts
    }

    /// Forgets the previous frame so that the next [`Renderer::render`] clears the screen and draws
    /// everything. Call this after the terminal was resized or its contents were damaged.
    pub fn invalidate(&mut self) {
        self.prev = None;
        self.cursor = None;
        self.cursor_visible = None;
    }

    /// Appends the bytes that bring the screen to `next` with the text cursor at `cursor` (hidden
    /// when `None` or outside the buffer), wrapped in synchronized output. Returns `false` and
    /// appends nothing when the screen already shows exactly that.
    pub fn render(&mut self, next: &Buffer, cursor: Option<(u16, u16)>, out: &mut Vec<u8>) -> bool {
        let start = out.len();
        out.extend_from_slice(SYNC_BEGIN);
        let body_start = out.len();

        let drew = diff(self.prev.as_ref(), next, &self.opts, out);

        let want = cursor.filter(|&(x, y)| x < next.width() && y < next.height());
        match want {
            Some((x, y)) => {
                if drew || self.cursor != Some((x, y)) || self.cursor_visible != Some(true) {
                    let _ = write!(out, "\x1b[{};{}H", y + 1, x + 1);
                    if self.cursor_visible != Some(true) {
                        out.extend_from_slice(b"\x1b[?25h");
                    }
                    self.cursor = Some((x, y));
                    self.cursor_visible = Some(true);
                }
            }
            None => {
                if self.cursor_visible != Some(false) {
                    out.extend_from_slice(b"\x1b[?25l");
                    self.cursor_visible = Some(false);
                }
                self.cursor = None;
            }
        }

        if out.len() == body_start {
            out.truncate(start);
            return false;
        }
        out.extend_from_slice(SYNC_END);
        if drew {
            self.prev = Some(next.clone());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Rect;

    fn opts() -> RenderOptions {
        RenderOptions::new(ColorDepth::TrueColor, false)
    }

    fn diff_bytes(prev: &Buffer, next: &Buffer) -> Vec<u8> {
        let mut out = Vec::new();
        diff(Some(prev), next, &opts(), &mut out);
        out
    }

    fn text(prev: &Buffer, next: &Buffer) -> String {
        String::from_utf8(diff_bytes(prev, next)).unwrap()
    }

    #[test]
    fn identical_buffers_produce_no_bytes() {
        let mut a = Buffer::new(10, 3);
        a.set_string(1, 1, "hello 世界", Style::new().with_bold(true));
        let b = a.clone();
        let mut out = Vec::new();
        assert!(!diff(Some(&a), &b, &opts(), &mut out));
        assert!(out.is_empty());
    }

    #[test]
    fn only_changed_cells_are_emitted() {
        let mut a = Buffer::new(10, 2);
        a.set_string(0, 0, "abcdef", Style::new());
        let mut b = a.clone();
        b.set_string(2, 0, "X", Style::new());
        b.set_string(5, 0, "Y", Style::new());
        // Cursor to (3, 1) 1-based row 1 col 3, X; then forward 2 columns, Y.
        assert_eq!(text(&a, &b), "\x1b[1;3HX\x1b[2CY");
    }

    #[test]
    fn adjacent_changes_need_no_cursor_move() {
        let mut a = Buffer::new(10, 1);
        a.set_string(0, 0, "abcdef", Style::new());
        let mut b = a.clone();
        b.set_string(1, 0, "XYZ", Style::new());
        assert_eq!(text(&a, &b), "\x1b[1;2HXYZ");
    }

    #[test]
    fn changes_on_other_rows_use_absolute_moves() {
        let a = Buffer::new(5, 3);
        let mut b = a.clone();
        b.set_string(4, 0, "a", Style::new());
        b.set_string(0, 2, "b", Style::new());
        // The write in the last column leaves the cursor position unknown.
        assert_eq!(text(&a, &b), "\x1b[1;5Ha\x1b[3;1Hb");
    }

    #[test]
    fn style_changes_emit_only_the_difference() {
        let a = Buffer::new(8, 1);
        let mut b = a.clone();
        let bold_red = Style::new().with_bold(true).with_fg(Color::Indexed(1));
        let bold_green = Style::new().with_bold(true).with_fg(Color::Indexed(2));
        b.set_string(0, 0, "ab", bold_red);
        b.set_string(2, 0, "c", bold_green);
        b.set_string(3, 0, "d", Style::new());
        // Same style continues without a new SGR; only fg changes, then reset of both.
        assert_eq!(text(&a, &b), "\x1b[1;1H\x1b[1;31mab\x1b[32mc\x1b[22;39md");
    }

    #[test]
    fn style_state_is_reset_at_end_of_frame() {
        let a = Buffer::new(4, 1);
        let mut b = a.clone();
        b.set_string(0, 0, "a", Style::new().with_underline(true));
        assert_eq!(text(&a, &b), "\x1b[1;1H\x1b[4ma\x1b[0m");
    }

    #[test]
    fn style_only_change_redraws_the_cell() {
        let mut a = Buffer::new(4, 1);
        a.set_string(0, 0, "ab", Style::new());
        let mut b = a.clone();
        b.set_string(1, 0, "b", Style::new().with_reverse(true));
        assert_eq!(text(&a, &b), "\x1b[1;2H\x1b[7mb\x1b[0m");
    }

    #[test]
    fn colours_by_depth() {
        let a = Buffer::new(4, 1);
        let mut b = a.clone();
        b.set_string(
            0,
            0,
            "x",
            Style::new()
                .with_fg(Color::Rgb(255, 0, 0))
                .with_bg(Color::Indexed(12)),
        );
        let mut out = Vec::new();
        diff(Some(&a), &b, &opts(), &mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\x1b[1;1H\x1b[38;2;255;0;0;104mx\x1b[0m"
        );
        let mut out = Vec::new();
        diff(
            Some(&a),
            &b,
            &RenderOptions::new(ColorDepth::Ansi256, false),
            &mut out,
        );
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\x1b[1;1H\x1b[38;5;196;104mx\x1b[0m"
        );
    }

    #[test]
    fn colours_that_quantize_equal_are_not_redrawn() {
        let mut a = Buffer::new(4, 1);
        a.set_string(0, 0, "x", Style::new().with_fg(Color::Rgb(255, 0, 0)));
        let mut b = a.clone();
        b.clear();
        b.set_string(0, 0, "x", Style::new().with_fg(Color::Rgb(254, 0, 0)));
        let o256 = RenderOptions::new(ColorDepth::Ansi256, false);
        let mut out = Vec::new();
        assert!(!diff(Some(&a), &b, &o256, &mut out));
        assert!(diff(Some(&a), &b, &opts(), &mut out));
    }

    #[test]
    fn italic_is_suppressed_for_screen_terms() {
        assert!(suppress_italic_for_term(Some("screen")));
        assert!(suppress_italic_for_term(Some("screen-256color")));
        assert!(!suppress_italic_for_term(Some("xterm-256color")));
        assert!(!suppress_italic_for_term(None));

        let a = Buffer::new(4, 1);
        let mut b = a.clone();
        b.set_string(0, 0, "i", Style::new().with_italic(true));
        let mut out = Vec::new();
        diff(
            Some(&a),
            &b,
            &RenderOptions::new(ColorDepth::TrueColor, true),
            &mut out,
        );
        assert_eq!(String::from_utf8(out).unwrap(), "\x1b[1;1Hi");
        assert_eq!(text(&a, &b), "\x1b[1;1H\x1b[3mi\x1b[0m");
    }

    #[test]
    fn cursor_is_resynchronised_after_a_wide_grapheme() {
        let a = Buffer::new(10, 1);
        let mut b = a.clone();
        b.set_string(0, 0, "a世b", Style::new());
        // `b` directly follows the wide grapheme but is preceded by an absolute move.
        assert_eq!(text(&a, &b), "\x1b[1;1Ha世\x1b[1;4Hb");
    }

    #[test]
    fn cursor_is_resynchronised_after_a_narrow_cluster() {
        let a = Buffer::new(10, 1);
        let mut b = a.clone();
        // ` \u{FE0F}` is one cell here, but some terminals draw it two cells wide.
        b.set_string(0, 0, "a \u{FE0F}b\u{E4}c", Style::new());
        assert_eq!(
            text(&a, &b),
            "\x1b[1;1Ha \x1b[1;2H \u{FE0F}\x1b[1;3Hb\u{E4}c"
        );
    }

    #[test]
    fn clusters_of_uncertain_width_are_drawn_over_painted_cells() {
        let a = Buffer::new(10, 1);
        let mut b = a.clone();
        // A terminal drawing the keycap one cell wide must not leave the second cell unpainted.
        b.set_string(
            0,
            0,
            "A\u{FE0F}\u{20E3}",
            Style::new().with_bg(Color::Rgb(1, 2, 3)),
        );
        assert_eq!(
            text(&a, &b),
            "\x1b[1;1H\x1b[48;2;1;2;3m  \x1b[1;1HA\u{FE0F}\u{20E3}\x1b[0m"
        );
    }

    #[test]
    fn wide_overwrite_redraws_the_blanked_neighbour() {
        let mut a = Buffer::new(6, 1);
        a.set_string(0, 0, "世界", Style::new());
        let mut b = a.clone();
        b.set_string(1, 0, "x", Style::new());
        // Left half of 世 becomes a blank (x=0), x lands in x=1; 界 is untouched.
        assert_eq!(text(&a, &b), "\x1b[1;1H x");
    }

    #[test]
    fn narrow_overwritten_by_wide_draws_the_wide_grapheme_once() {
        let mut a = Buffer::new(6, 1);
        a.set_string(0, 0, "abcd", Style::new());
        let mut b = a.clone();
        b.set_string(1, 0, "世", Style::new());
        assert_eq!(text(&a, &b), "\x1b[1;2H世");
    }

    #[test]
    fn restyled_tail_of_a_four_cell_grapheme_redraws_it_once() {
        let rocket = "\u{1F680}\u{1F3FD}";
        let mut a = Buffer::new(6, 1);
        a.set_string(0, 0, rocket, Style::new());
        let mut b = a.clone();
        b.patch_style(Rect::new(1, 0, 3, 1), Style::new().with_bold(true));
        assert_eq!(text(&a, &b), format!("\x1b[1;1H    \x1b[1;1H{rocket}"));
    }

    #[test]
    fn first_frame_clears_and_draws_only_non_blank_cells() {
        let mut b = Buffer::new(6, 2);
        b.set_string(1, 1, "hi", Style::new());
        let mut out = Vec::new();
        assert!(diff(None, &b, &opts(), &mut out));
        assert_eq!(String::from_utf8(out).unwrap(), "\x1b[0m\x1b[2J\x1b[2;2Hhi");
    }

    #[test]
    fn size_change_forces_full_redraw() {
        let a = Buffer::new(4, 1);
        let mut b = Buffer::new(5, 1);
        b.set_string(0, 0, "z", Style::new());
        let mut out = Vec::new();
        diff(Some(&a), &b, &opts(), &mut out);
        assert!(out.starts_with(b"\x1b[0m\x1b[2J"));
    }

    #[test]
    fn renderer_wraps_in_sync_and_skips_identical_frames() {
        let mut r = Renderer::new(opts());
        let mut b = Buffer::new(5, 1);
        b.set_string(0, 0, "hey", Style::new());
        let mut out = Vec::new();
        assert!(r.render(&b, None, &mut out));
        assert!(out.starts_with(SYNC_BEGIN));
        assert!(out.ends_with(SYNC_END));
        assert!(String::from_utf8_lossy(&out).contains("\x1b[?25l"));

        out.clear();
        assert!(!r.render(&b, None, &mut out));
        assert!(out.is_empty(), "identical frame must write nothing");

        let mut c = b.clone();
        c.set_string(0, 0, "J", Style::new());
        assert!(r.render(&c, None, &mut out));
        assert_eq!(
            String::from_utf8(out.clone()).unwrap(),
            "\x1b[?2026h\x1b[1;1HJ\x1b[?2026l"
        );

        out.clear();
        r.invalidate();
        assert!(r.render(&c, None, &mut out));
        assert!(String::from_utf8_lossy(&out).contains("\x1b[2J"));
    }

    #[test]
    fn renderer_moves_cursor_only_when_needed() {
        let mut r = Renderer::new(opts());
        let b = Buffer::new(5, 2);
        let mut out = Vec::new();
        r.render(&b, Some((1, 1)), &mut out);
        assert!(String::from_utf8_lossy(&out).ends_with("\x1b[2;2H\x1b[?25h\x1b[?2026l"));

        out.clear();
        assert!(!r.render(&b, Some((1, 1)), &mut out));
        assert!(out.is_empty());

        assert!(r.render(&b, Some((3, 0)), &mut out));
        assert_eq!(
            String::from_utf8(out.clone()).unwrap(),
            "\x1b[?2026h\x1b[1;4H\x1b[?2026l"
        );

        // Drawing moves the real cursor, so it is placed again even though it did not change.
        out.clear();
        let mut c = b.clone();
        c.set_string(0, 1, "q", Style::new());
        r.render(&c, Some((3, 0)), &mut out);
        assert!(String::from_utf8_lossy(&out).ends_with("\x1b[1;4H\x1b[?2026l"));

        out.clear();
        assert!(r.render(&c, None, &mut out));
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\x1b[?2026h\x1b[?25l\x1b[?2026l"
        );
    }
}
