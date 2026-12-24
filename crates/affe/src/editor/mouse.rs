//! Mouse handling of the editor: the patched `BufferControl.mouse_handler` and the wheel
//! functions `_scroll_down` / `_scroll_up` of the Python editor.
//!
//! Only the **left** button does anything (prompt_toolkit's parser maps only button 0 to
//! press/release/drag); horizontal wheels never reach the editor and neither does a pointer that
//! moves with no button held.
//!
//! # Clicks and drags
//!
//! - **Press** (the editor must be focused: an unfocused editor ignores it and only takes the
//!   focus on the *release*, see below): the cursor goes to the clicked position, which is
//!   remembered, and an (empty) selection is started there. The editor captures the pointer
//!   until the release.
//! - **Drag**: moves the cursor to the pointer, which extends the selection from the press.
//!   Dragging above or below the text window uses the first or last drawn row; Python does not
//!   scroll then either, and neither does this editor (there is no auto-scroll).
//! - **Release**: moves the cursor to the pointer and ends the drag; if the cursor is where the
//!   press put it, the selection is dropped (a plain click). A release that does not belong to a
//!   press of the editor (the click that only moved the focus here) does nothing.
//! - **Double click** (two releases within 0.3 s on the same cell with the same button, see
//!   [`igel::DoubleClickDetector`]): selects the word under the pointer (the `Ctrl+W` word, but
//!   without its "selection exists" quirk) with the cursor at its end; in the margins the whole
//!   line (without its line break). Nothing happens on whitespace.
//!
//! Where the click lands (see [`super::view::hit_test`]): the cell's grapheme (either cell of a wide
//! one, any cell of an expanded tab); right of a line, its end; below the text, the last drawn
//! row; in the line-number margin, the git blame margin and the git prefix, column 0 of the line
//! shown on that row; in the git minimap column, the end of the row (the Python handler covers the
//! whole window including both margins).
//!
//! # Scrollbar
//!
//! The scrollbar can be dragged (Python had no scrollbar dragging):
//!
//! - **Press** on the button grabs it at the pressed row; a press on the track first moves the
//!   button so that its middle is under the pointer, then grabs it there. The press works whether
//!   or not the editor has the focus (the release then focuses it, as any click does).
//! - **Drag** moves the button with the pointer (above or below the bar, it stops at the ends):
//!   the view scrolls to the first line whose button starts at that row. Moving the button to the
//!   bottom shows the end of the document.
//! - **Release** ends the drag; it is not a click (no selection change, no double click).
//!
//! The editor always keeps the cursor in view, so a cursor that scrolls out is moved into the
//! window: to the start of its first row (scrolling down past it) or of its last row (scrolling up
//! past it), and the selection is dropped then, as the wheel does. A cursor that stays visible
//! keeps its position and the selection.
//!
//! # Focus
//!
//! igel focuses the clicked widget on the *release* (`FocusOnClick::Up`, the Python
//! `focus_on_click`): the press that arrives while the editor is not focused is ignored, so
//! clicking the editor only moves the focus and the cursor stays where it was.
//!
//! # Wheel
//!
//! One wheel step (`n` steps for a merged event) first exits the selection. Then, scrolling down:
//! if the cursor is above the last visible line it jumps to column 0 of that line (this uses up one
//! step); otherwise it moves down `count = 1 + ACCELERATION / dt` lines (rounded down, see
//! [`ACCELERATION`]), where `dt` is the time since the previous *scroll* (a jump does not count, as
//! in Python, which stored the time only after scrolling). Up mirrors this with the first visible
//! line. The viewport follows the cursor through the usual scroll-to-cursor logic of the next
//! render.
//!
//! Differences from Python, all deliberate:
//!
//! - The acceleration is halved: Python's `count` is `int(1 + (1 / dt) / 200)`, i.e. an
//!   [`ACCELERATION`] of 5 ms; here it is 2.5 ms.
//! - The times are the event stamps ([`igel::MouseEvent::time`]), never the clock, so the
//!   behaviour is deterministic.
//! - Python's `count` is 1 for the first wheel event and when `dt` is 0 (a `ZeroDivisionError`);
//!   so it is here. There is no other cap: the buffer clamps the move at the document ends.
//! - A merged wheel event (igel folds the queued steps of a burst into one event with a `count`
//!   and the time of the *last* step) behaves like `n` steps: the elapsed time since the previous
//!   scroll is spread evenly over the scrolling steps (`dt = elapsed / steps`), each of them moves
//!   `1 + ACCELERATION / dt` lines. In a steady stream of wheel events this equals what the
//!   individual deltas give.
//! - Python's wheel handler acts on the *focused* buffer whichever widget the pointer is over,
//!   so wheeling over the status bar (or with the find bar focused) scrolls it, or edits the wrong
//!   widget. Here the wheel scrolls the editor only when the pointer is over the editor.

use std::time::{Duration, Instant};

use igel::widgets::scrollbar::Thumb;
use igel::{
    DoubleClickDetector, EventResult, MouseButton, MouseEvent, MouseKind, Rect, WheelDirection,
};

use super::EditorView;
use super::margins::scrollbar_thumb;
use super::navigation::select_word;
use super::view::{CursorLine, Hit, Place, Scroll, hit_test, scroll_to_cursor};

/// The editor's state between mouse events.
#[derive(Debug, Default)]
pub(super) struct MouseState {
    /// Python's `_selecting_text`: a press of the editor is in progress.
    selecting: bool,
    /// Python's `_old_cursor_position`: where the press put the cursor.
    press_cursor: usize,
    clicks: DoubleClickDetector,
    /// The stamp of the last wheel event that scrolled (Python's `last_scroll_time`).
    last_scroll: Option<Instant>,
    /// A drag of the scrollbar is in progress.
    scrollbar: Option<ScrollbarDrag>,
}

/// The state of a scrollbar drag, fixed at the press.
#[derive(Debug, Clone, Copy)]
struct ScrollbarDrag {
    /// The bar (the scrollbar column of the last render).
    bar: Rect,
    /// The row of the button the pointer holds, counted from the button's top.
    grab: u16,
    /// The height of the button at the press (kept for the whole drag, so it does not wobble).
    height: u16,
}

/// The wheel acceleration: one wheel step moves `1 + ACCELERATION / dt` lines (rounded down) when
/// the previous scroll was `dt` ago. Python used 5 ms (`int(1 + (1 / dt) / 200)`), which jumps too
/// far when scrolling fast.
pub const ACCELERATION: Duration = Duration::from_micros(2500);

/// How many lines one wheel step moves when the previous scroll was `dt` ago:
/// `1 + ACCELERATION / dt` rounded down (see [`ACCELERATION`]), and 1 when there is no previous
/// scroll or `dt` is zero (Python's `NameError` / `ZeroDivisionError`).
pub fn lines_for_step(dt: Option<Duration>) -> usize {
    match dt {
        Some(dt) if !dt.is_zero() => {
            let extra = ACCELERATION.as_nanos() / dt.as_nanos();
            usize::try_from(extra).map_or(usize::MAX, |extra| extra.saturating_add(1))
        }
        _ => 1,
    }
}

/// How many lines `steps` wheel steps arriving at `now` move, given the stamp of the previous
/// scroll (see the module docs for how a merged event is spread over its steps).
pub fn lines_for_steps(steps: u32, previous: Option<Instant>, now: Instant) -> usize {
    if steps == 0 {
        return 0;
    }
    let per_step = previous
        .and_then(|p| now.checked_duration_since(p))
        .map(|elapsed| elapsed / steps);
    lines_for_step(per_step).saturating_mul(steps as usize)
}

impl EditorView {
    /// The char index in the document a hit refers to (column 0 for the margins).
    fn hit_index(&self, hit: Hit) -> usize {
        let start = self.buffer.line_start(hit.line);
        match hit.place {
            Place::Margin => start,
            Place::Char(index) => start + index,
        }
    }

    fn hit_at(&self, x: u16, y: u16) -> Option<Hit> {
        let width = usize::from(self.text_area.width);
        hit_test(self.text_area, &self.screen_rows, x, y, |line| {
            self.layout_line(line, width)
        })
    }

    /// Handles a mouse event aimed at the editor; `focused` is whether it has the keyboard focus.
    pub(super) fn handle_mouse(&mut self, event: &MouseEvent, focused: bool) -> EventResult {
        match event.kind {
            MouseKind::Drag(MouseButton::Left) if self.mouse.scrollbar.is_some() => {
                self.scrollbar_follow(event.y)
            }
            MouseKind::Up(MouseButton::Left) if self.mouse.scrollbar.is_some() => {
                let result = self.scrollbar_follow(event.y);
                self.mouse.scrollbar = None;
                result
            }
            MouseKind::Down(MouseButton::Left) if self.on_scrollbar(event.x, event.y) => {
                self.scrollbar_down(event.y)
            }
            MouseKind::Down(MouseButton::Left) if focused => self.mouse_down(event),
            MouseKind::Drag(MouseButton::Left) if self.mouse.selecting => self.mouse_drag(event),
            MouseKind::Up(MouseButton::Left) if self.mouse.selecting => self.mouse_up(event),
            MouseKind::Wheel { direction, count } => self.mouse_wheel(direction, count, event.time),
            _ => EventResult::Ignored,
        }
    }

    fn mouse_down(&mut self, event: &MouseEvent) -> EventResult {
        let Some(hit) = self.hit_at(event.x, event.y) else {
            return EventResult::Ignored;
        };
        self.mouse.selecting = true;
        let index = self.hit_index(hit);
        self.buffer.set_cursor(index);
        self.mouse.press_cursor = self.buffer.cursor();
        self.buffer.start_selection();
        EventResult::Handled
    }

    fn mouse_drag(&mut self, event: &MouseEvent) -> EventResult {
        if let Some(hit) = self.hit_at(event.x, event.y) {
            self.buffer.set_cursor(self.hit_index(hit));
        }
        EventResult::Handled
    }

    fn mouse_up(&mut self, event: &MouseEvent) -> EventResult {
        self.mouse.selecting = false;
        let hit = self.hit_at(event.x, event.y);
        if let Some(hit) = hit {
            self.buffer.set_cursor(self.hit_index(hit));
        }
        if self.buffer.cursor() == self.mouse.press_cursor {
            self.buffer.clear_selection();
        }
        if self.mouse.clicks.observe(event) {
            if hit.is_some_and(|h| h.place == Place::Margin) {
                let (line, _) = self.buffer.cursor_line_col();
                let (start, end) = (self.buffer.line_start(line), self.buffer.line_end(line));
                if start != end {
                    self.buffer.select(start, end);
                }
            } else {
                select_word(&mut self.buffer);
            }
        }
        EventResult::Handled
    }

    fn mouse_wheel(&mut self, direction: WheelDirection, steps: u32, time: Instant) -> EventResult {
        self.buffer.clear_selection();
        let down = direction == WheelDirection::Down;
        let mut steps = steps.max(1);
        let (line, _) = self.buffer.cursor_line_col();
        let edge = if down {
            self.screen_rows.last()
        } else {
            self.screen_rows.first()
        };
        if let Some(edge) = edge
            && (if down {
                line < edge.line
            } else {
                line > edge.line
            })
        {
            // Jump to the edge of the window first; that uses up a step.
            self.buffer.set_cursor(self.buffer.line_start(edge.line));
            steps -= 1;
        }
        if steps > 0 {
            let count = lines_for_steps(steps, self.mouse.last_scroll, time);
            if down {
                self.buffer.move_down(count);
            } else {
                self.buffer.move_up(count);
            }
            self.mouse.last_scroll = Some(time);
        }
        EventResult::Handled
    }

    /// Whether `(x, y)` is on the scrollbar of the last render.
    fn on_scrollbar(&self, x: u16, y: u16) -> bool {
        self.scrollbar.is_some_and(|(bar, _)| {
            (bar.x..bar.x + bar.width).contains(&x) && (bar.y..bar.y + bar.height).contains(&y)
        })
    }

    /// A press on the scrollbar: grab the button (see the module docs).
    fn scrollbar_down(&mut self, y: u16) -> EventResult {
        let Some((bar, thumb)) = self.scrollbar else {
            return EventResult::Ignored;
        };
        let row = y.saturating_sub(bar.y).min(bar.height - 1);
        let height = thumb.bottom - thumb.top;
        let grab = if (thumb.top..thumb.bottom).contains(&row) {
            row - thumb.top
        } else {
            height / 2
        };
        self.mouse.scrollbar = Some(ScrollbarDrag { bar, grab, height });
        self.scrollbar_follow(y)
    }

    /// Moves the button of the scrollbar drag so that the grabbed row is at screen row `y`.
    fn scrollbar_follow(&mut self, y: u16) -> EventResult {
        let Some(drag) = self.mouse.scrollbar else {
            return EventResult::Ignored;
        };
        let top = i32::from(y) - i32::from(drag.bar.y) - i32::from(drag.grab);
        let target = self.scroll_for_thumb_top(top, drag);
        if target != self.scroll {
            self.scroll = target;
            self.keep_cursor_in(target);
        }
        EventResult::Handled
    }

    /// The scroll offset whose scrollbar button starts at row `top` of the bar.
    fn scroll_for_thumb_top(&self, top: i32, drag: ScrollbarDrag) -> Scroll {
        let content = self.buffer.line_count();
        let rows = drag.bar.height;
        let last = self.last_scroll();
        if top <= 0 {
            return Scroll::default();
        }
        let top = top as u16;
        if top.saturating_add(drag.height) >= rows {
            return last;
        }
        // Where the button of a scroll offset starts (the scrollbar's own geometry).
        let thumb_top = |line: usize| {
            scrollbar_thumb(line, content, rows, 1, false).map_or(0, |t: Thumb| t.top)
        };
        if thumb_top(self.scroll.line) == top {
            return self.scroll; // the button would not move
        }
        // The first line whose button starts at `top`: `top = int(rows * line / content)`.
        let mut line = (usize::from(top) * content).div_ceil(usize::from(rows));
        while line < content && thumb_top(line) < top {
            line += 1;
        }
        let target = Scroll { line, row: 0 };
        if (target.line, target.row) > (last.line, last.row) {
            last
        } else {
            target
        }
    }

    /// The scroll offset that shows the end of the document at the bottom of the window.
    fn last_scroll(&self) -> Scroll {
        let width = usize::from(self.text_area.width);
        let height = usize::from(self.text_area.height);
        let line = self.buffer.line_count().saturating_sub(1);
        let layout = self.layout_line(line, width);
        let cursor = CursorLine {
            line,
            index: layout.char_len(),
            layout: &layout,
        };
        scroll_to_cursor(
            Scroll::default(),
            &cursor,
            height,
            self.buffer.line_count(),
            |i| self.layout_line(i, width).height(),
        )
    }

    /// After scrolling to `top`: moves a cursor that is no longer in the window into it.
    fn keep_cursor_in(&mut self, top: Scroll) {
        let width = usize::from(self.text_area.width);
        let height = usize::from(self.text_area.height).max(1);
        let (line, col) = self.buffer.cursor_line_col();
        let cursor = (line, self.layout_line(line, width).cursor_pos(col).0);
        // The last row in the window, walking down from the top row.
        let mut bottom = (top.line, top.row);
        let mut left = height;
        let mut l = top.line;
        let mut row = top.row;
        while left > 0 && l < self.buffer.line_count() {
            let rows = self.layout_line(l, width).height().max(1);
            let shown = rows.saturating_sub(row).min(left).max(1);
            bottom = (l, row + shown - 1);
            left = left.saturating_sub(shown);
            l += 1;
            row = 0;
        }
        let first = (top.line, top.row);
        let target = if cursor < first {
            first
        } else if cursor > bottom {
            bottom
        } else {
            return;
        };
        let layout = self.layout_line(target.0, width);
        let offset = layout.row(target.1).first().map_or(0, |p| p.char_start);
        self.buffer.clear_selection();
        self.buffer
            .set_cursor(self.buffer.line_start(target.0) + offset);
    }
}

#[cfg(test)]
mod tests;
