//! The margins of the editor: columns left and right of the text that show per-line information.
//!
//! Python builds the text window with `left_margins=[git blame, line numbers]` and
//! `right_margins=[scrollbar, git minimap]` (prompt_toolkit lays margins out in list order:
//! left ones from the left edge inwards, right ones from the text outwards). [`MarginSet`] keeps
//! the same ordered lists of [`Margin`]s so the later tasks only add an entry:
//!
//! | list  | order, outermost first                   | now                         | later          |
//! |-------|------------------------------------------|-----------------------------|----------------|
//! | left  | git blame, line numbers                  | [`GitBlameMargin`] (0 wide while blame is off) | |
//! | right | scrollbar, git minimap (rightmost)       | [`ScrollbarMargin`], [`GitMinimapMargin`] | |
//!
//! The 2-column git diff prefix is not a margin: it is drawn *inside* the text window, between
//! the line numbers and the text, in front of every row (wrapped rows included, and blank when
//! the line has no mark), and takes part in wrapping, so it is the [`LINE_PREFIX_WIDTH`] of
//! [`Margins`] rather than an entry of these lists. [`git_prefix`] draws it.
//!
//! A margin sees the rows the text window displayed ([`MarginInfo`]) like prompt_toolkit's
//! `WindowRenderInfo`; the text is laid out first (its width depends on the margins' widths,
//! which only depend on the line count) and the margins are drawn afterwards.

use igel::widgets::scrollbar::{self, Thumb};
use igel::{Buffer, Rect, RenderCtx};

use super::view::Margins;
use crate::git::Mark;

pub mod git_blame;
pub mod git_prefix;
pub mod minimap;

pub use git_blame::{BlameInfo, BlameState, GitBlameMargin};
pub use minimap::GitMinimapMargin;

/// Width of the git diff prefix inside the text window (`█ `/`▂ ` marks, two blanks without one).
pub const LINE_PREFIX_WIDTH: u16 = 2;

/// What a margin knows about the text window it is drawn next to (a subset of prompt_toolkit's
/// `WindowRenderInfo`).
#[derive(Debug, Clone, Copy)]
pub struct MarginInfo<'a> {
    /// The logical line of each displayed row, top to bottom (`displayed_lines`): a wrapped line
    /// appears once per row it occupies.
    pub displayed_lines: &'a [usize],
    /// The number of logical lines of the document (`content_height`; the empty line after a
    /// final newline counts).
    pub line_count: usize,
    /// The line holding the cursor.
    pub cursor_line: usize,
    /// The index of the first visible logical line (`vertical_scroll`).
    pub vertical_scroll: usize,
    /// The height of the text window in rows.
    pub window_height: u16,
    /// The git marks by line, sorted (`Globals.git_status_by_line`), for the minimap.
    pub git_marks: &'a [(usize, Mark)],
    /// What the git blame margin shows; `None` while blame mode is off.
    pub blame: Option<BlameInfo<'a>>,
}

/// A column left or right of the text.
pub trait Margin {
    /// The width in columns, given the number of lines of the document and the width the git
    /// blame margin wants ([`BlameState::width`]; only that margin looks at it).
    fn width(&self, line_count: usize, blame_width: u16) -> u16;

    /// Draws the margin into `area` (as wide as [`width`](Self::width) unless the screen is too
    /// narrow, as tall as the text window).
    fn render(&self, info: &MarginInfo<'_>, area: Rect, buf: &mut Buffer, ctx: &RenderCtx<'_>);
}

/// The ordered margins of an editor.
pub struct MarginSet {
    left: Vec<Box<dyn Margin>>,
    right: Vec<Box<dyn Margin>>,
}

impl MarginSet {
    /// The margins of the editor: `[blame, line numbers]` and `[scrollbar, git minimap]`.
    pub fn standard() -> MarginSet {
        MarginSet {
            left: vec![Box::new(GitBlameMargin), Box::new(LineNumberMargin)],
            right: vec![Box::new(ScrollbarMargin), Box::new(GitMinimapMargin)],
        }
    }

    /// The space the margins take for a document of `line_count` lines, with a blame margin of
    /// `blame_width` columns.
    pub fn margins(&self, line_count: usize, blame_width: u16) -> Margins {
        let sum = |list: &[Box<dyn Margin>]| {
            list.iter().fold(0u16, |n, m| {
                n.saturating_add(m.width(line_count, blame_width))
            })
        };
        Margins {
            left: sum(&self.left),
            right: sum(&self.right),
            prefix: LINE_PREFIX_WIDTH,
        }
    }

    /// Draws every margin of an editor shown in `area`; `margins` is [`Self::margins`] for the
    /// document. Margins that do not fit on a narrow screen are clipped (and later ones vanish).
    pub fn render(
        &self,
        area: Rect,
        margins: Margins,
        blame_width: u16,
        info: &MarginInfo<'_>,
        buf: &mut Buffer,
        ctx: &RenderCtx<'_>,
    ) {
        let end = area.x + area.width;
        // Left margins from the left edge inwards.
        let mut x = area.x;
        for margin in &self.left {
            let width = margin.width(info.line_count, blame_width).min(end - x);
            margin.render(info, Rect::new(x, area.y, width, area.height), buf, ctx);
            x += width;
        }
        // Right margins from the text outwards, in the space left of the right edge.
        let mut x = end.saturating_sub(margins.right).max(x);
        for margin in &self.right {
            let width = margin.width(info.line_count, blame_width).min(end - x);
            margin.render(info, Rect::new(x, area.y, width, area.height), buf, ctx);
            x += width;
        }
    }
}

/// `NumberedMargin`: the line numbers.
///
/// - The width is `max(3, digits(line_count) + 2)`.
/// - Each line shows `' %i '` right-justified to the width, in `class:line-number`; the line with
///   the cursor in `class:line-number,current-line-number`.
/// - A row that continues the line displayed in the row above shows `'↳ '` right-justified, in
///   `class:line-number` + bold. As in Python this compares with the *displayed* row above only:
///   if the top row is the continuation of a line scrolled partly out of view it still shows the
///   line number.
/// - Rows below the end of the document are blank in `class:line-number`.
pub struct LineNumberMargin;

/// Width of the line-number margin for a document of `line_count` lines.
pub fn line_number_width(line_count: usize) -> u16 {
    let digits = line_count.max(1).ilog10() as u16 + 1;
    (digits + 2).max(3)
}

/// `text.rjust(width)` for narrow characters.
fn rjust(text: &str, width: usize) -> String {
    format!("{text:>width$}")
}

impl Margin for LineNumberMargin {
    fn width(&self, line_count: usize, _blame_width: u16) -> u16 {
        line_number_width(line_count)
    }

    fn render(&self, info: &MarginInfo<'_>, area: Rect, buf: &mut Buffer, ctx: &RenderCtx<'_>) {
        let style = ctx.style("class:line-number");
        let current = ctx.style("class:line-number,current-line-number");
        let continuation = ctx.style("class:line-number bold");
        let width = usize::from(line_number_width(info.line_count));
        buf.fill(area, style);
        let mut last = None;
        for (row, &line) in info
            .displayed_lines
            .iter()
            .enumerate()
            .take(usize::from(area.height))
        {
            let (text, style) = if last == Some(line) {
                (rjust("↳ ", width), continuation)
            } else if line == info.cursor_line {
                (rjust(&format!(" {} ", line + 1), width), current)
            } else {
                (rjust(&format!(" {} ", line + 1), width), style)
            };
            last = Some(line);
            // Every char is one cell wide; clip to the room there is.
            let text: String = text.chars().take(usize::from(area.width)).collect();
            let y = area.y + row as u16;
            buf.fill(Rect::new(area.x, y, area.width, 1), style);
            buf.set_string(area.x, y, &text, style);
        }
    }
}

/// The patched `ScrollbarMargin`: one column, no arrows.
pub struct ScrollbarMargin;

impl Margin for ScrollbarMargin {
    fn width(&self, _line_count: usize, _blame_width: u16) -> u16 {
        1
    }

    fn render(&self, info: &MarginInfo<'_>, area: Rect, buf: &mut Buffer, ctx: &RenderCtx<'_>) {
        let thumb = scrollbar_thumb_for(info);
        scrollbar::draw(
            buf,
            area,
            thumb,
            ctx.style("class:scrollbar.background"),
            ctx.style("class:scrollbar.button"),
        );
    }
}

/// The scrollbar button of the window described by `info`.
pub fn scrollbar_thumb_for(info: &MarginInfo<'_>) -> Option<Thumb> {
    // `displayed_lines` has one entry per screen row, so a wrapped line appears several times:
    // count each line once, because `content_height` and `vertical_scroll` are in lines too.
    let mut unique: Vec<usize> = info.displayed_lines.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let last_line_visible = info
        .line_count
        .checked_sub(1)
        .is_some_and(|last| unique.binary_search(&last).is_ok());
    scrollbar_thumb(
        info.vertical_scroll,
        info.line_count,
        info.window_height,
        unique.len(),
        last_line_visible,
    )
}

/// The geometry of `ScrollbarMargin.create_margin` over plain numbers: the rows
/// `thumb.top..thumb.bottom` of a bar `window_height` rows tall show the button.
///
/// - `vertical_scroll`: index of the first visible line; `content_height`: number of lines;
///   `visible_line_count`: number of *distinct* lines displayed; `last_line_visible`: whether the
///   last line (`content_height - 1`) is displayed.
/// - top = `min(int(h * vscroll / content), h - 1)`; bottom = `h` if the last line is visible, else
///   `int(h * (vscroll + visible) / content)`, forced into `top + 1 ..= h`.
/// - `None` (nothing is drawn) when there is no content (Python's `ZeroDivisionError`) or the
///   window has no rows.
///
/// The arithmetic is done in `f64` exactly as Python does it (`window_height * (a / float(b))`),
/// which can differ in rare cases from the integer division of
/// [`igel::widgets::scrollbar::thumb`] (e.g. `49 * (1 / 49)` is `0.99…` and rounds down to 0
/// where `49 * 1 / 49` is exactly 1). `igel`'s helper is left untouched.
pub fn scrollbar_thumb(
    vertical_scroll: usize,
    content_height: usize,
    window_height: u16,
    visible_line_count: usize,
    last_line_visible: bool,
) -> Option<Thumb> {
    if content_height == 0 || window_height == 0 {
        return None;
    }
    let h = usize::from(window_height);
    let content = content_height as f64;
    let fraction_above = vertical_scroll as f64 / content;
    let fraction_end = (vertical_scroll + visible_line_count) as f64 / content;
    let top = ((h as f64 * fraction_above) as usize).min(h - 1);
    let bottom = if last_line_visible {
        h
    } else {
        (h as f64 * fraction_end) as usize
    };
    // At least one row high, never past the bottom of the window.
    let bottom = bottom.max(top + 1).min(h);
    Some(Thumb {
        top: top as u16,
        bottom: bottom as u16,
    })
}

#[cfg(test)]
mod tests;
