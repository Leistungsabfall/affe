//! [`ScrollView`]: read-only scrollable text with a scrollbar.

use std::ops::Range;

use crate::buffer::{Buffer, Rect};
use crate::key::{Key, KeyCode};
use crate::layout::{Axis, Dimension};
use crate::mouse::{MouseButton, MouseKind, WheelDirection};
use crate::style::Style;
use crate::text::{grapheme_cells, str_width};
use crate::widget::{EventCtx, EventResult, InputEvent, LayoutQuery, RenderCtx, Widget};

use super::scrollbar;
use super::to_u16;

/// Rows scrolled per mouse wheel step.
const WHEEL_ROWS: usize = 3;

/// A style applied to the chars `range` of one line (char offsets, not bytes or cells), on top of
/// the view's own style: the hook for Markdown or syntax highlighting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// The chars covered.
    pub range: Range<usize>,
    /// The style merged over the base style.
    pub style: Style,
}

/// One screen row: chars `start..end` of line `line`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    line: usize,
    start: usize,
    end: usize,
}

/// Read-only multi-line text with a one-column scrollbar on the right, like the read-only
/// `TextArea` of the Python editor's scrollable dialogs (Readme, Changelog, licences).
///
/// - Long lines are soft-wrapped to the width (grapheme and wide-character aware); turn it off
///   with [`ScrollView::wrap`]`(false)` to clip them instead.
/// - **Keys:** Up/Down scroll one row, PageUp/PageDown a page minus one row, Home/End jump to the
///   top/bottom. The mouse wheel scrolls three rows per step, and the scrollbar can be dragged
///   (see [`scrollbar::Drag`]). **Everything else is left
///   ignored** — in particular Enter, Space, Esc and Backspace, so that a surrounding
///   [`Dialog`](super::Dialog) (or the application) can close on them, and Tab.
/// - **Scrollbar:** style classes `scrollbar.background` and `scrollbar.button`; the geometry is
///   [`scrollbar::thumb`] over the wrapped rows. Nothing is drawn when the text is empty.
/// - **Highlighting:** [`ScrollView::set_spans`] attaches styles to ranges of chars per line.
/// - **Style class:** `text-area` (change it with [`ScrollView::class`]).
///
/// Empty text (`""`) has no rows; any other text has `text.split('\n').count()` lines, so a
/// trailing newline gives a final empty line, as in the editor.
#[derive(Debug, Clone)]
pub struct ScrollView {
    lines: Vec<String>,
    spans: Vec<Vec<Span>>,
    wrap: bool,
    class: String,
    /// Blank cells left of the text (in the text style).
    padding_left: u16,
    /// The first visible row.
    scroll: usize,
    rows: Vec<Row>,
    /// The text width `rows` was computed for.
    rows_width: Option<u16>,
    /// The text height of the last render, for paging before the first event.
    height: u16,
    size: Option<(u16, u16)>,
    /// A drag of the scrollbar in progress.
    drag: Option<scrollbar::Drag>,
}

impl ScrollView {
    /// A view of `text`, scrolled to the top.
    pub fn new(text: &str) -> ScrollView {
        let mut view = ScrollView {
            lines: Vec::new(),
            spans: Vec::new(),
            wrap: true,
            class: "text-area".to_owned(),
            padding_left: 0,
            scroll: 0,
            rows: Vec::new(),
            rows_width: None,
            height: 0,
            size: None,
            drag: None,
        };
        view.set_text(text);
        view
    }

    /// Replaces the text (and drops the spans); scrolls back to the top.
    pub fn set_text(&mut self, text: &str) {
        self.lines = if text.is_empty() {
            Vec::new()
        } else {
            text.replace("\r\n", "\n")
                .split('\n')
                .map(str::to_owned)
                .collect()
        };
        self.spans = vec![Vec::new(); self.lines.len()];
        self.scroll = 0;
        self.rows_width = None;
    }

    /// Sets the styled ranges, one list per line (missing lines have none).
    pub fn set_spans(&mut self, spans: Vec<Vec<Span>>) {
        self.spans = spans;
        self.spans.resize(self.lines.len(), Vec::new());
    }

    /// Turns soft wrapping on (the default) or off.
    #[must_use]
    pub fn wrap(mut self, wrap: bool) -> ScrollView {
        self.wrap = wrap;
        self.rows_width = None;
        self
    }

    /// Sets the style class (default `text-area`).
    #[must_use]
    pub fn class(mut self, class: &str) -> ScrollView {
        self.class = class.to_owned();
        self
    }

    /// Leaves `cells` blank columns (in the text style) left of the text; the text wraps in what
    /// remains. Default 0.
    #[must_use]
    pub fn padding_left(mut self, cells: u16) -> ScrollView {
        self.padding_left = cells;
        self.rows_width = None;
        self
    }

    /// The columns of `area` the text is drawn in: right of the padding, left of the scrollbar.
    fn text_area(&self, area: Rect) -> Rect {
        let available = area.width.saturating_sub(1);
        let padding = self.padding_left.min(available);
        Rect::new(area.x + padding, area.y, available - padding, area.height)
    }

    /// Sets the preferred size (columns including the padding and the scrollbar, rows). The
    /// default is the padding, the longest line and the scrollbar by the number of lines; layouts clamp it to the room there
    /// is, so a very long text simply fills the screen.
    #[must_use]
    pub fn preferred_size(mut self, width: u16, height: u16) -> ScrollView {
        self.size = Some((width, height));
        self
    }

    /// The number of logical lines.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// The number of screen rows at the width of the last render (equal to the line count when
    /// nothing wraps).
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The first visible row.
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Scrolls so that row `row` is first (clamped to the last page).
    pub fn set_scroll(&mut self, row: usize) {
        self.scroll = row.min(self.max_scroll(self.height));
    }

    /// Scrolls to the end.
    pub fn scroll_to_end(&mut self) {
        self.scroll = self.max_scroll(self.height);
    }

    fn max_scroll(&self, height: u16) -> usize {
        self.rows.len().saturating_sub(usize::from(height))
    }

    /// Recomputes the rows for a text width and clamps the scroll.
    fn layout_rows(&mut self, text_width: u16, height: u16) {
        if self.rows_width != Some(text_width) {
            self.rows = if self.wrap {
                wrap_lines(&self.lines, usize::from(text_width.max(1)))
            } else {
                (0..self.lines.len())
                    .map(|line| Row {
                        line,
                        start: 0,
                        end: self.lines[line].chars().count(),
                    })
                    .collect()
            };
            self.rows_width = Some(text_width);
        }
        self.height = height;
        self.scroll = self.scroll.min(self.max_scroll(height));
    }

    fn scroll_by(&mut self, delta: isize) {
        let max = self.max_scroll(self.height);
        self.scroll = self.scroll.saturating_add_signed(delta).min(max);
    }

    /// The button of the scrollbar for a view `height` rows tall.
    fn thumb(&self, height: u16) -> Option<scrollbar::Thumb> {
        scrollbar::thumb(height, self.rows.len(), self.scroll, usize::from(height))
    }

    /// Scrolls for the scrollbar drag `drag` with the pointer at screen row `y` of a view in `area`.
    fn drag_to(&mut self, drag: scrollbar::Drag, y: u16, area: Rect) {
        let row = i32::from(y) - i32::from(area.y);
        self.scroll = drag.scroll(
            row,
            area.height,
            self.rows.len(),
            usize::from(area.height),
            self.scroll,
            self.max_scroll(area.height),
        );
    }
}

/// Splits every line into rows of at most `width` cells, never inside a grapheme; a wide
/// grapheme that does not fit the rest of a row starts the next one. Empty lines are one row.
fn wrap_lines(lines: &[String], width: usize) -> Vec<Row> {
    let mut rows = Vec::new();
    for (line, text) in lines.iter().enumerate() {
        let (mut start, mut chars, mut used) = (0, 0, 0);
        for g in grapheme_cells(text) {
            let w = g.width;
            if used + w > width && chars > start {
                rows.push(Row {
                    line,
                    start,
                    end: chars,
                });
                start = chars;
                used = 0;
            }
            used += w;
            chars += g.text.chars().count();
        }
        rows.push(Row {
            line,
            start,
            end: chars,
        });
    }
    rows
}

impl<M> Widget<M> for ScrollView {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let base = ctx.style(&format!("class:{}", self.class));
        buf.fill(area, base);
        if area.width == 0 || area.height == 0 {
            return;
        }
        let text_area = self.text_area(area);
        self.layout_rows(text_area.width, area.height);

        let visible = self
            .rows
            .iter()
            .skip(self.scroll)
            .take(usize::from(area.height));
        for (i, row) in visible.enumerate() {
            let y = area.y + i as u16;
            let spans = &self.spans[row.line];
            let (mut x, mut char_idx) = (text_area.x, 0usize);
            let right = text_area.right();
            for g in grapheme_cells(&self.lines[row.line]) {
                let first = char_idx;
                char_idx += g.text.chars().count();
                if first < row.start {
                    continue;
                }
                if first >= row.end || u32::from(x) + g.width as u32 > right {
                    break;
                }
                let style = spans
                    .iter()
                    .filter(|s| s.range.contains(&first))
                    .fold(base, |acc, s| acc.merge(s.style));
                buf.set_string(x, y, g.text, style);
                x += g.width as u16;
            }
        }

        let thumb = self.thumb(area.height);
        let column = Rect::new(area.x + area.width - 1, area.y, 1, area.height);
        scrollbar::draw(
            buf,
            column,
            thumb,
            ctx.style("class:scrollbar.background"),
            ctx.style("class:scrollbar.button"),
        );
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let area = ctx.area();
        self.layout_rows(self.text_area(area).width, area.height);
        let page = area.height.saturating_sub(1).max(1) as isize;
        match event {
            InputEvent::Key(key) if *key == Key::plain(key.code) => match key.code {
                KeyCode::Up => self.scroll_by(-1),
                KeyCode::Down => self.scroll_by(1),
                KeyCode::PageUp => self.scroll_by(-page),
                KeyCode::PageDown => self.scroll_by(page),
                KeyCode::Home => self.scroll = 0,
                KeyCode::End => self.scroll = self.max_scroll(area.height),
                _ => return EventResult::Ignored,
            },
            InputEvent::Mouse(m) => match m.kind {
                MouseKind::Wheel { direction, count } => {
                    let rows = isize::try_from(WHEEL_ROWS * count as usize).unwrap_or(isize::MAX);
                    match direction {
                        WheelDirection::Up => self.scroll_by(-rows),
                        WheelDirection::Down => self.scroll_by(rows),
                    }
                }
                MouseKind::Down(MouseButton::Left)
                    if area.width > 0
                        && m.x == area.x + area.width - 1
                        && area.contains(m.x, m.y) =>
                {
                    let Some(thumb) = self.thumb(area.height) else {
                        return EventResult::Ignored;
                    };
                    let drag = scrollbar::Drag::press(thumb, m.y - area.y);
                    self.drag = Some(drag);
                    self.drag_to(drag, m.y, area);
                }
                MouseKind::Drag(MouseButton::Left) => match self.drag {
                    Some(drag) => self.drag_to(drag, m.y, area),
                    None => return EventResult::Ignored,
                },
                MouseKind::Up(MouseButton::Left) => match self.drag.take() {
                    Some(drag) => self.drag_to(drag, m.y, area),
                    None => return EventResult::Ignored,
                },
                _ => return EventResult::Ignored,
            },
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn dimension(&self, axis: Axis, _cross: u16, _query: &dyn LayoutQuery) -> Dimension {
        let (w, h) = self.size.unwrap_or_else(|| {
            let width = self.lines.iter().map(|l| str_width(l)).max().unwrap_or(0);
            (
                to_u16(width + usize::from(self.padding_left) + 1),
                to_u16(self.lines.len()),
            )
        });
        match axis {
            Axis::Horizontal => Dimension::preferred(w),
            Axis::Vertical => Dimension::preferred(h),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Color;
    use crate::widgets::testutil::Harness;

    fn numbered(n: usize) -> String {
        (1..=n)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn view(width: u16, height: u16, text: &str) -> Harness<()> {
        let mut h = Harness::new(width, height);
        let id = h.ui.add(ScrollView::new(text));
        h.ui.set_root(id);
        h.draw();
        h
    }

    /// The rows of the rightmost column painted with the scrollbar button colour.
    fn thumb_rows(h: &Harness<()>) -> Vec<u16> {
        let (w, height) = (h.tb.screen().width(), h.tb.screen().height());
        (0..height)
            .filter(|&y| h.tb.style_at(w - 1, y).bg == Some(Color::Rgb(0x88, 0x88, 0x88)))
            .collect()
    }

    fn bar_rows(h: &Harness<()>) -> usize {
        let (w, height) = (h.tb.screen().width(), h.tb.screen().height());
        (0..height)
            .filter(|&y| h.tb.style_at(w - 1, y).bg == Some(Color::Rgb(0x44, 0x44, 0x44)))
            .count()
    }

    fn scroll_of(h: &Harness<()>) -> usize {
        let id = h.ui.root().unwrap();
        h.ui.get::<ScrollView>(id).unwrap().scroll()
    }

    #[test]
    fn scrollview_snapshots() {
        let mut h = view(14, 5, &numbered(12));
        insta::assert_snapshot!("top", h.snapshot());
        h.press(KeyCode::End);
        insta::assert_snapshot!("bottom", h.snapshot());
    }

    #[test]
    fn empty_content_renders_no_scrollbar() {
        let h = view(10, 4, "");
        assert!(thumb_rows(&h).is_empty());
        assert_eq!(bar_rows(&h), 0);
        assert_eq!(h.text(), "");
    }

    #[test]
    fn content_that_fits_fills_the_scrollbar() {
        let h = view(10, 6, "a\nb\nc");
        assert_eq!(thumb_rows(&h), [0, 1, 2, 3, 4, 5]);
        assert_eq!(bar_rows(&h), 0);
    }

    #[test]
    fn thumb_geometry_follows_the_scroll_and_touches_the_bottom_at_the_end() {
        let mut h = view(10, 10, &numbered(40));
        // 40 rows, 10 visible: bottom = int(10 * 10 / 40) = 2, top 0 -> but a thumb is at least
        // one row: rows 0..2.
        assert_eq!(thumb_rows(&h), [0, 1]);
        h.press(KeyCode::PageDown);
        assert_eq!(scroll_of(&h), 9);
        // top = int(10 * 9 / 40) = 2, bottom = int(10 * 19 / 40) = 4
        assert_eq!(thumb_rows(&h), [2, 3]);
        h.press(KeyCode::End);
        assert_eq!(scroll_of(&h), 30);
        assert_eq!(
            *thumb_rows(&h).last().unwrap(),
            9,
            "the last line touches the bottom"
        );
        assert_eq!(thumb_rows(&h), [7, 8, 9]);
        // Background and button together cover the bar.
        assert_eq!(thumb_rows(&h).len() + bar_rows(&h), 10);
    }

    #[test]
    fn huge_content_clamps_the_thumb_to_one_row() {
        let text = "x\n".repeat(5000);
        let mut h = view(8, 6, &text);
        assert_eq!(thumb_rows(&h), [0]);
        h.press(KeyCode::End);
        assert_eq!(thumb_rows(&h), [5]);
    }

    #[test]
    fn paging_and_line_scrolling() {
        let mut h = view(12, 5, &numbered(12));
        h.press(KeyCode::Down);
        assert_eq!(scroll_of(&h), 1);
        h.press(KeyCode::Up);
        h.press(KeyCode::Up);
        assert_eq!(scroll_of(&h), 0);
        h.press(KeyCode::PageDown);
        assert_eq!(scroll_of(&h), 4, "a page is the height minus one row");
        assert_eq!(h.lines()[0], "line 5");
        h.press(KeyCode::PageDown);
        h.press(KeyCode::PageDown);
        assert_eq!(scroll_of(&h), 7, "never past the last page");
        assert_eq!(h.lines()[4], "line 12");
        h.press(KeyCode::PageUp);
        assert_eq!(scroll_of(&h), 3);
        h.press(KeyCode::Home);
        assert_eq!(scroll_of(&h), 0);
    }

    // ---- dragging the scrollbar ----------------------------------------------------------------
    //
    // 100 lines in 10 rows (12 columns, the scrollbar is column 11): the button is one row
    // (`10 * 10 / 100 = 1`), its top is `10 * scroll / 100`, the last page starts at 90.

    #[test]
    fn dragging_the_button_scrolls_the_view() {
        let mut h = view(12, 10, &numbered(100));
        h.mouse_down(11, 0);
        assert_eq!(scroll_of(&h), 0, "grabbing the button does not scroll");
        h.mouse_drag(11, 5);
        assert_eq!(scroll_of(&h), 50);
        assert_eq!(h.lines()[0], "line 51");
        assert_eq!(thumb_rows(&h), [5]);
        h.mouse_drag(11, 3);
        assert_eq!(scroll_of(&h), 30);
        h.mouse_up(11, 3);
        assert_eq!(scroll_of(&h), 30);
        // The drag is over: further drag events do nothing.
        h.mouse_drag(11, 8);
        assert_eq!(scroll_of(&h), 30);
    }

    #[test]
    fn dragging_past_the_ends_of_the_bar_stops_at_the_top_and_the_end() {
        let mut h = view(12, 10, &numbered(100));
        h.mouse_down(11, 0);
        h.mouse_drag(11, 40);
        assert_eq!(scroll_of(&h), 90, "the last page");
        assert_eq!(h.lines()[9], "line 100");
        h.mouse_drag(11, 0);
        assert_eq!(scroll_of(&h), 0);
        h.mouse_up(11, 0);
    }

    #[test]
    fn the_drag_continues_outside_the_view() {
        // The view is the left part of the screen; the pointer leaves it while dragging.
        let mut h = Harness::<()>::new(30, 10);
        let id = h.ui.add(ScrollView::new(&numbered(100)));
        let other = h.ui.add(ScrollView::new("other"));
        let root = h.ui.add(
            crate::widget::VSplit::new()
                .child(id, Dimension::fixed(12))
                .child(other, Dimension::fill()),
        );
        h.ui.set_root(root);
        h.draw();
        h.mouse_down(11, 0);
        h.mouse_drag(25, 4);
        assert_eq!(h.ui.get::<ScrollView>(id).unwrap().scroll(), 40);
        h.mouse_up(25, 4);
        assert_eq!(h.ui.get::<ScrollView>(other).unwrap().scroll(), 0);
    }

    #[test]
    fn a_press_on_the_track_jumps_the_button_under_the_pointer() {
        // 40 lines in 10 rows: the button is rows 0..2 (`10 * 10 / 40 = 2`).
        let mut h = view(12, 10, &numbered(40));
        assert_eq!(thumb_rows(&h), [0, 1]);
        h.mouse_down(11, 6);
        // Held at its middle (row 1 of the button), so its top goes to row 5: 5 * 40 / 10 = 20.
        assert_eq!(scroll_of(&h), 20);
        assert_eq!(thumb_rows(&h), [5, 6]);
        h.mouse_up(11, 6);
        assert_eq!(scroll_of(&h), 20);
    }

    #[test]
    fn presses_on_the_text_or_on_a_view_that_fits_do_not_scroll() {
        let mut h = view(12, 10, &numbered(100));
        h.mouse_down(3, 5);
        h.mouse_drag(3, 9);
        h.mouse_up(3, 9);
        assert_eq!(scroll_of(&h), 0);
        let mut h = view(12, 10, &numbered(5));
        h.mouse_down(11, 2);
        h.mouse_drag(11, 9);
        h.mouse_up(11, 9);
        assert_eq!(scroll_of(&h), 0);
    }

    #[test]
    fn mouse_wheel_scrolls_three_rows_per_step() {
        let mut h = view(12, 5, &numbered(30));
        h.wheel(2, 2, WheelDirection::Down, 2);
        assert_eq!(scroll_of(&h), 6);
        h.wheel(2, 2, WheelDirection::Up, 1);
        assert_eq!(scroll_of(&h), 3);
        h.wheel(2, 2, WheelDirection::Up, 10);
        assert_eq!(scroll_of(&h), 0);
    }

    #[test]
    fn closing_keys_are_left_to_the_dialog() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let mut h = view(12, 5, &numbered(30));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        h.ui.set_fallback(move |event, _| {
            if let InputEvent::Key(k) = event {
                log.borrow_mut().push(k.code);
            }
            EventResult::Handled
        });
        for code in [
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Esc,
            KeyCode::Backspace,
        ] {
            h.press(code);
        }
        assert_eq!(
            *seen.borrow(),
            [
                KeyCode::Enter,
                KeyCode::Char(' '),
                KeyCode::Esc,
                KeyCode::Backspace
            ]
        );
        assert_eq!(scroll_of(&h), 0);
    }

    #[test]
    fn long_lines_wrap_by_cells_and_never_split_a_wide_character() {
        let mut h = view(7, 6, "abcdefghij\n世界世界世\n");
        // Text width is 6.
        assert_eq!(h.lines(), ["abcdef", "ghij", "世界世", "界世", "", ""]);
        h.press(KeyCode::End);
        // 5 rows (the last, empty line included) in 6 rows: nothing to scroll.
        assert_eq!(scroll_of(&h), 0);
        let id = h.ui.root().unwrap();
        assert_eq!(h.ui.get::<ScrollView>(id).unwrap().row_count(), 5);
    }

    #[test]
    fn wrapping_can_be_turned_off() {
        let mut h = Harness::<()>::new(6, 2);
        let id = h.ui.add(ScrollView::new("abcdefghij\nxy").wrap(false));
        h.ui.set_root(id);
        h.draw();
        assert_eq!(h.lines(), ["abcde", "xy"]);
    }

    #[test]
    fn left_padding_shifts_the_text_and_wraps_in_what_remains() {
        let mut h = Harness::<()>::new(6, 3);
        let id = h.ui.add(ScrollView::new("abcdefg\nxy").padding_left(1));
        h.ui.set_root(id);
        h.draw();
        // One blank cell, four text cells, the scrollbar column.
        assert_eq!(h.lines(), [" abcd", " efg", " xy"]);
        let view = h.ui.get::<ScrollView>(id).unwrap();
        assert_eq!(view.row_count(), 3);
        let preferred = <ScrollView as Widget<()>>::dimension(
            view,
            Axis::Horizontal,
            0,
            &crate::widgets::testutil::NoQuery,
        );
        assert_eq!(
            preferred.preferred,
            1 + 7 + 1,
            "padding, longest line, scrollbar"
        );
    }

    #[test]
    fn spans_style_ranges_of_chars() {
        let mut h = Harness::<()>::new(12, 3);
        let mut view = ScrollView::new("# Title\nsome 世界 text");
        view.set_spans(vec![
            vec![Span {
                range: 0..7,
                style: Style::parse("bold #f80").unwrap(),
            }],
            vec![Span {
                range: 5..7,
                style: Style::parse("underline").unwrap(),
            }],
        ]);
        let id = h.ui.add(view);
        h.ui.set_root(id);
        h.draw();
        assert_eq!(h.tb.style_at(0, 0).bold, Some(true));
        assert_eq!(h.tb.style_at(6, 0).fg, Some(Color::Rgb(0xff, 0x88, 0x00)));
        assert_eq!(h.tb.style_at(4, 1).underline, None);
        assert_eq!(h.tb.style_at(5, 1).underline, Some(true));
        assert_eq!(
            h.tb.style_at(6, 1).underline,
            Some(true),
            "wide char: both cells"
        );
        assert_eq!(
            h.tb.style_at(8, 1).underline,
            Some(true),
            "second wide char"
        );
        assert_eq!(h.tb.style_at(9, 1).underline, None);
        insta::assert_snapshot!("spans", h.snapshot());
    }

    #[test]
    fn resizing_rewraps_and_keeps_the_scroll_in_range() {
        let mut h = view(12, 4, &numbered(20));
        h.press(KeyCode::End);
        assert_eq!(scroll_of(&h), 16);
        h.resize(12, 30);
        assert_eq!(scroll_of(&h), 0);
        h.resize(3, 2);
        h.resize(1, 1);
        h.resize(0, 0);
    }
}
