//! [`LineInput`]: a single-line text field built on [`TextBuffer`].

use crate::buffer::{Buffer, Rect};
use crate::key::{Key, KeyCode, Modifiers};
use crate::layout::{Axis, Dimension};
use crate::mouse::{DoubleClickDetector, MouseButton, MouseEvent, MouseKind};
use crate::text::{grapheme_cells, str_width};
use crate::textbuf::TextBuffer;
use crate::widget::{EventCtx, EventResult, InputEvent, LayoutQuery, RenderCtx, Widget};

use super::ClipboardProvider;

type OnChange<M> = Box<dyn Fn(&str) -> M>;

/// A single-line text input.
///
/// # Editing
///
/// Typing replaces the selection (or inserts); Backspace and Delete remove the selection or one
/// grapheme; Left/Right/Home/End move (a plain Left/Right with a selection collapses it to its
/// start/end), the same keys with Shift extend the selection; Ctrl+A selects everything;
/// Ctrl+Z / Ctrl+Y undo and redo (typing runs are one undo step, see [`TextBuffer`]); Ctrl+C,
/// Ctrl+X and Ctrl+V use the [`ClipboardProvider`] given with [`LineInput::with_clipboard`]
/// (without one they are ignored). A [paste event](InputEvent::Paste) inserts the text with line
/// breaks turned into spaces.
///
/// **Not consumed**, so that parents and the focus manager can use them: Enter (it emits the
/// message set with [`LineInput::on_enter`], if any, but is still reported as ignored), Esc, Tab,
/// Up, Down, function keys and every Ctrl/Alt combination not listed above.
///
/// # Mouse
///
/// A press places the cursor, dragging selects, a double click selects the word under the pointer.
///
/// # Display
///
/// The text scrolls horizontally to keep the cursor visible when it is wider than the field.
/// Everything is grapheme and wide-character aware (the cursor never splits a cluster; a wide
/// character cut by the left edge is shown as a blank).
///
/// # Styling
///
/// Style class [`class`](LineInput::class) (default `text-area`), or the
/// [invalid class](LineInput::invalid_class) while [`LineInput::set_invalid`] is on (the find field
/// uses it for "no match"); `selected` for the selection.
pub struct LineInput<M = ()> {
    buffer: TextBuffer,
    /// How many cells the text is scrolled to the left.
    scroll: usize,
    width: Dimension,
    class: String,
    invalid_class: String,
    invalid: bool,
    select_all_on_focus: bool,
    clipboard: Option<Box<dyn ClipboardProvider>>,
    on_change: Option<OnChange<M>>,
    on_enter: Option<M>,
    clicks: DoubleClickDetector,
    dragging: bool,
}

impl<M> Default for LineInput<M> {
    fn default() -> Self {
        LineInput::new()
    }
}

impl<M> LineInput<M> {
    /// An empty input.
    pub fn new() -> LineInput<M> {
        LineInput {
            buffer: TextBuffer::new(""),
            scroll: 0,
            width: Dimension::fill(),
            class: "text-area".to_owned(),
            invalid_class: "text-area.invalid".to_owned(),
            invalid: false,
            select_all_on_focus: false,
            clipboard: None,
            on_change: None,
            on_enter: None,
            clicks: DoubleClickDetector::new(),
            dragging: false,
        }
    }

    /// An input that starts with `text` (cursor at the end).
    pub fn with_text(text: &str) -> LineInput<M> {
        let mut input = LineInput::new();
        input.set_text(text);
        input
    }

    /// Sets the style class used normally (default `text-area`).
    #[must_use]
    pub fn class(mut self, class: &str) -> LineInput<M> {
        self.class = class.to_owned();
        self
    }

    /// Sets the style class used while [invalid](LineInput::set_invalid).
    #[must_use]
    pub fn invalid_class(mut self, class: &str) -> LineInput<M> {
        self.invalid_class = class.to_owned();
        self
    }

    /// Wants `width` cells when there is room (it shrinks and grows with the layout).
    #[must_use]
    pub fn width(mut self, width: u16) -> LineInput<M> {
        self.width = Dimension::preferred(width);
        self
    }

    /// Sets the horizontal size hint explicitly.
    #[must_use]
    pub fn dimension(mut self, width: Dimension) -> LineInput<M> {
        self.width = width;
        self
    }

    /// Selects all the text whenever the input gets the keyboard focus (off by default; a click
    /// that focuses the field then also selects everything).
    #[must_use]
    pub fn select_all_on_focus(mut self, on: bool) -> LineInput<M> {
        self.select_all_on_focus = on;
        self
    }

    /// Sets the clipboard used by Ctrl+C, Ctrl+X and Ctrl+V.
    #[must_use]
    pub fn with_clipboard(mut self, clipboard: impl ClipboardProvider + 'static) -> LineInput<M> {
        self.clipboard = Some(Box::new(clipboard));
        self
    }

    /// Sets the function producing the message emitted after every user edit (typing, deleting,
    /// pasting, cutting, undo, redo), given the new text. [`LineInput::set_text`] does not emit.
    #[must_use]
    pub fn on_change(mut self, f: impl Fn(&str) -> M + 'static) -> LineInput<M> {
        self.on_change = Some(Box::new(f));
        self
    }

    /// Sets the message emitted on Enter (which is nevertheless left unconsumed).
    #[must_use]
    pub fn on_enter(mut self, message: M) -> LineInput<M> {
        self.on_enter = Some(message);
        self
    }

    /// The text.
    pub fn text(&self) -> String {
        self.buffer.text()
    }

    /// Replaces the text, puts the cursor at the end, clears the selection and the undo history.
    /// Line breaks become spaces. Emits nothing.
    pub fn set_text(&mut self, text: &str) {
        self.buffer = TextBuffer::new(&single_line(text));
        self.buffer.move_doc_end();
        self.scroll = 0;
    }

    /// The underlying buffer (cursor, selection, undo state).
    pub fn buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// The underlying buffer, mutably (for programmatic edits; they do not emit messages).
    pub fn buffer_mut(&mut self) -> &mut TextBuffer {
        &mut self.buffer
    }

    /// Selects all the text (cursor at the end).
    pub fn select_all(&mut self) {
        self.buffer.select_all();
    }

    /// Switches the invalid style on or off.
    pub fn set_invalid(&mut self, invalid: bool) {
        self.invalid = invalid;
    }

    /// Whether the invalid style is on.
    pub fn is_invalid(&self) -> bool {
        self.invalid
    }

    /// The horizontal scroll, in cells (for tests and diagnostics).
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Scrolls so that the cursor is visible in a field `width` cells wide, and so that no more
    /// than necessary is scrolled away when the text got shorter.
    fn ensure_visible(&mut self, width: usize) {
        if width == 0 {
            return;
        }
        let col = self.buffer.display_col(self.buffer.cursor());
        let total = str_width(&self.buffer.text()) + 1; // room for the cursor after the last cell
        if col < self.scroll {
            self.scroll = col;
        } else if col >= self.scroll + width {
            self.scroll = col + 1 - width;
        }
        self.scroll = self.scroll.min(total.saturating_sub(width));
    }

    /// The char index under the screen column `x` of a field drawn in `area`.
    fn index_at(&self, area: Rect, x: u16) -> usize {
        let cell = self.scroll + usize::from(x.saturating_sub(area.x));
        self.buffer.char_at_display_col(0, cell)
    }

    /// Selects the run of word characters (or of blanks, or of other characters) around `idx`.
    fn select_word_at(&mut self, idx: usize) {
        let chars: Vec<char> = self.buffer.text().chars().collect();
        if chars.is_empty() {
            return;
        }
        let at = idx.min(chars.len() - 1);
        let class = |c: char| {
            if c.is_alphanumeric() || c == '_' {
                2
            } else if c.is_whitespace() {
                1
            } else {
                0
            }
        };
        let kind = class(chars[at]);
        let mut start = at;
        while start > 0 && class(chars[start - 1]) == kind {
            start -= 1;
        }
        let mut end = at + 1;
        while end < chars.len() && class(chars[end]) == kind {
            end += 1;
        }
        self.buffer.select(start, end);
    }
}

/// Line breaks become spaces.
fn single_line(text: &str) -> String {
    text.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

impl<M: Clone + 'static> LineInput<M> {
    /// Runs an editing action and emits the change message if the text changed.
    fn edit(&mut self, ctx: &mut EventCtx<'_, M>, action: impl FnOnce(&mut Self)) {
        let before = self.buffer.revision();
        action(self);
        if self.buffer.revision() != before
            && let Some(f) = &self.on_change
        {
            ctx.emit(f(&self.buffer.text()));
        }
    }

    fn move_cursor(&mut self, extend: bool, to: impl FnOnce(&mut TextBuffer)) {
        if extend {
            self.buffer.extend_selection();
        } else {
            self.buffer.clear_selection();
        }
        to(&mut self.buffer);
    }

    fn key(&mut self, key: Key, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let shift = key.mods.contains(Modifiers::SHIFT);
        let plain = key.mods.without(Modifiers::SHIFT).is_empty();
        let ctrl_only = key.mods == Modifiers::CTRL;

        if let Some(c) = key.text() {
            self.edit(ctx, |s| {
                s.buffer.type_char(c);
            });
            return EventResult::Handled;
        }
        if ctrl_only {
            return self.ctrl_key(key.code, ctx);
        }
        if !plain {
            return EventResult::Ignored;
        }
        match key.code {
            KeyCode::Backspace if !shift => self.edit(ctx, |s| {
                if !s.buffer.delete_selection() {
                    s.buffer.delete_backward(1);
                }
            }),
            KeyCode::Delete if !shift => self.edit(ctx, |s| {
                if !s.buffer.delete_selection() {
                    s.buffer.delete_forward(1);
                }
            }),
            KeyCode::Left => match self.buffer.selection_range() {
                Some(r) if !shift => {
                    self.buffer.clear_selection();
                    self.buffer.set_cursor(r.start);
                }
                _ => self.move_cursor(shift, |b| {
                    b.move_left();
                }),
            },
            KeyCode::Right => match self.buffer.selection_range() {
                Some(r) if !shift => {
                    self.buffer.clear_selection();
                    self.buffer.set_cursor(r.end);
                }
                _ => self.move_cursor(shift, |b| {
                    b.move_right();
                }),
            },
            KeyCode::Home => self.move_cursor(shift, TextBuffer::move_line_start),
            KeyCode::End => self.move_cursor(shift, TextBuffer::move_line_end),
            KeyCode::Enter => {
                if let Some(message) = &self.on_enter {
                    ctx.emit(message.clone());
                }
                return EventResult::Ignored;
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }

    fn ctrl_key(&mut self, code: KeyCode, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let KeyCode::Char(c) = code else {
            return EventResult::Ignored;
        };
        match c {
            'a' => self.buffer.select_all(),
            'z' => self.edit(ctx, |s| {
                s.buffer.clear_selection();
                s.buffer.undo();
            }),
            'y' => self.edit(ctx, |s| {
                s.buffer.clear_selection();
                s.buffer.redo();
            }),
            'c' | 'x' | 'v' if self.clipboard.is_none() => return EventResult::Ignored,
            'c' => self.copy(),
            'x' => self.edit(ctx, |s| {
                s.copy();
                s.buffer.delete_selection();
            }),
            'v' => {
                let text = self.clipboard.as_mut().and_then(|c| c.text());
                if let Some(text) = text {
                    self.edit(ctx, |s| s.insert_text(&text));
                }
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }

    fn copy(&mut self) {
        if let (Some(text), Some(clipboard)) =
            (self.buffer.selected_text(), self.clipboard.as_mut())
        {
            clipboard.set_text(&text);
        }
    }

    fn insert_text(&mut self, text: &str) {
        let text = single_line(text);
        if !text.is_empty() {
            self.buffer.replace_selection(&text);
        }
    }

    fn mouse(&mut self, m: &MouseEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let area = ctx.area();
        match m.kind {
            MouseKind::Down(MouseButton::Left) => {
                let idx = self.index_at(area, m.x);
                self.buffer.clear_selection();
                self.buffer.set_cursor(idx);
                self.buffer.start_selection();
                self.dragging = true;
            }
            MouseKind::Drag(MouseButton::Left) if self.dragging => {
                let idx = self.index_at(area, m.x);
                self.buffer.set_cursor(idx);
            }
            MouseKind::Up(MouseButton::Left) => {
                self.dragging = false;
                if self.clicks.observe(m) {
                    let idx = self.index_at(area, m.x);
                    self.select_word_at(idx);
                } else if self.buffer.selection_range().is_none() {
                    self.buffer.clear_selection();
                }
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Handled
    }
}

impl<M: Clone + 'static> Widget<M> for LineInput<M> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        self.ensure_visible(usize::from(area.width));
        let class = if self.invalid {
            &self.invalid_class
        } else {
            &self.class
        };
        let base = ctx.style(&format!("class:{class}"));
        let selected = ctx.style(&format!("class:{class} class:selected"));
        buf.fill(area, base);

        let selection = self.buffer.selection_range();
        let (left, right) = (self.scroll, self.scroll + usize::from(area.width));
        let text = self.buffer.text();
        let (mut cell, mut chars) = (0usize, 0usize);
        for g in grapheme_cells(&text) {
            let width = g.width;
            let len = g.text.chars().count();
            let (start, end) = (cell, cell + width);
            cell = end;
            let first_char = chars;
            chars += len;
            if width == 0 || end <= left {
                continue;
            }
            if start >= right {
                break;
            }
            let style = match &selection {
                Some(r) if r.contains(&first_char) => selected,
                _ => base,
            };
            let on_screen = area.x + (start.max(left) - left) as u16;
            if start < left || end > right {
                // A wide grapheme cut by an edge: show a blank in the visible half.
                buf.set_string(on_screen, area.y, " ", style);
            } else {
                buf.set_string(on_screen, area.y, g.text, style);
            }
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        match event {
            InputEvent::Key(key) => self.key(*key, ctx),
            InputEvent::Paste(text) => {
                let text = text.clone();
                self.edit(ctx, |s| s.insert_text(&text));
                EventResult::Handled
            }
            InputEvent::Mouse(m) => self.mouse(m, ctx),
        }
    }

    fn on_focus_changed(&mut self, focused: bool, _ctx: &mut EventCtx<'_, M>) {
        if focused && self.select_all_on_focus {
            self.buffer.select_all();
        }
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn cursor_position(&self, area: Rect) -> Option<(u16, u16)> {
        let col = self.buffer.display_col(self.buffer.cursor());
        let col = col.checked_sub(self.scroll)?;
        let col = col.min(usize::from(area.width.saturating_sub(1)));
        Some((area.x + col as u16, area.y))
    }

    fn dimension(&self, axis: Axis, _cross: u16, _query: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => Dimension::fixed(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mouse::DOUBLE_CLICK_WINDOW;
    use crate::widget::{HSplit, VSplit, WidgetId};
    use crate::widgets::MemoryClipboard;
    use crate::widgets::testutil::Harness;

    type Input = LineInput<String>;

    /// A harness `width` cells wide with one input of that width in the top row.
    fn field(width: u16, input: Input) -> (Harness<String>, WidgetId) {
        let mut h = Harness::new(width, 2);
        let id = h.ui.add(input);
        let row = h.ui.add(VSplit::new().child(id, Dimension::fixed(width)));
        let root = h.ui.add(HSplit::new().child(row, Dimension::fixed(1)));
        h.ui.set_root(root);
        h.draw();
        (h, id)
    }

    fn plain(width: u16) -> (Harness<String>, WidgetId) {
        field(
            width,
            LineInput::new().on_change(|t| format!("changed:{t}")),
        )
    }

    fn input(h: &Harness<String>, id: WidgetId) -> &Input {
        h.ui.get::<Input>(id).unwrap()
    }

    fn text(h: &Harness<String>, id: WidgetId) -> String {
        input(h, id).text()
    }

    #[test]
    fn snapshots() {
        let (mut h, id) = field(
            12,
            LineInput::with_text("hello world")
                .class("find-and-replace-textfield")
                .invalid_class("find-and-replace-textfield-no-match"),
        );
        insta::assert_snapshot!("cursor_at_end", h.snapshot());
        h.press(KeyCode::Home);
        h.key(Key::shift(KeyCode::Right));
        h.key(Key::shift(KeyCode::Right));
        h.key(Key::shift(KeyCode::Right));
        insta::assert_snapshot!("selection", h.snapshot());
        h.ui.get_mut::<Input>(id).unwrap().set_invalid(true);
        h.draw();
        insta::assert_snapshot!("invalid_style", h.snapshot());
    }

    #[test]
    fn scrolled_wide_text_snapshot() {
        let (mut h, _) = field(8, LineInput::with_text("ab世界cd世界ef"));
        insta::assert_snapshot!("scrolled_to_the_end", h.snapshot());
        h.press(KeyCode::Home);
        insta::assert_snapshot!("scrolled_back_home", h.snapshot());
    }

    #[test]
    fn typing_and_deleting() {
        let (mut h, id) = plain(20);
        h.type_text("abc");
        assert_eq!(text(&h, id), "abc");
        assert_eq!(h.messages, ["changed:a", "changed:ab", "changed:abc"]);
        h.press(KeyCode::Backspace);
        h.press(KeyCode::Left);
        h.press(KeyCode::Delete);
        assert_eq!(text(&h, id), "a");
        h.press(KeyCode::Home);
        h.press(KeyCode::Backspace); // nothing before the cursor: no change, no message
        assert_eq!(h.messages.len(), 5);
        h.type_text("X");
        h.press(KeyCode::End);
        assert_eq!(text(&h, id), "Xa");
        assert_eq!(h.tb.cursor(), Some((2, 0)));
    }

    #[test]
    fn selection_with_shift_arrows_and_replacement() {
        let (mut h, id) = plain(20);
        h.paste("hello world");
        h.press(KeyCode::Home);
        for _ in 0..5 {
            h.key(Key::shift(KeyCode::Right));
        }
        assert_eq!(
            input(&h, id).buffer().selected_text().as_deref(),
            Some("hello")
        );
        h.type_text("J");
        assert_eq!(text(&h, id), "J world");
        // Shift+End selects to the end; Backspace removes the selection as a whole.
        h.key(Key::shift(KeyCode::End));
        h.press(KeyCode::Backspace);
        assert_eq!(text(&h, id), "J");
        // A plain arrow collapses a selection to its edge.
        h.type_text("bc");
        h.key(Key::shift(KeyCode::Left));
        h.key(Key::shift(KeyCode::Left));
        h.press(KeyCode::Left);
        assert_eq!(input(&h, id).buffer().cursor(), 1);
        assert!(input(&h, id).buffer().selection_range().is_none());
    }

    #[test]
    fn ctrl_a_selects_all_and_typing_replaces() {
        let (mut h, id) = plain(20);
        h.type_text("old text");
        h.ctrl('a');
        assert_eq!(
            input(&h, id).buffer().selected_text().as_deref(),
            Some("old text")
        );
        h.type_text("new");
        assert_eq!(text(&h, id), "new");
    }

    #[test]
    fn undo_and_redo() {
        let (mut h, id) = plain(20);
        h.type_text("abc");
        h.press(KeyCode::Backspace);
        h.ctrl('z');
        assert_eq!(text(&h, id), "abc");
        h.ctrl('z');
        assert_eq!(text(&h, id), "");
        h.ctrl('y');
        assert_eq!(text(&h, id), "abc");
        assert_eq!(h.messages.last().unwrap(), "changed:abc");
    }

    #[test]
    fn clipboard_copy_cut_paste() {
        let clip = MemoryClipboard::new();
        let (mut h, id) = field(
            20,
            LineInput::with_text("one two").with_clipboard(clip.clone()),
        );
        h.press(KeyCode::Home);
        for _ in 0..3 {
            h.key(Key::shift(KeyCode::Right));
        }
        h.ctrl('c');
        assert_eq!(clip.contents(), "one");
        assert_eq!(text(&h, id), "one two");
        h.ctrl('x');
        assert_eq!(text(&h, id), " two");
        h.press(KeyCode::End);
        h.ctrl('v');
        assert_eq!(text(&h, id), " twoone");
        // A multi-line clipboard becomes one line.
        let mut c = clip.clone();
        c.set_text("a\r\nb\nc");
        h.ctrl('v');
        assert_eq!(text(&h, id), " twooneaa b c".replace("aa", "a"));
    }

    #[test]
    fn clipboard_keys_without_a_clipboard_are_ignored() {
        let (mut h, id) = plain(20);
        h.type_text("x");
        h.ctrl('c');
        h.ctrl('v');
        h.ctrl('x');
        assert_eq!(text(&h, id), "x");
    }

    #[test]
    fn paste_event_inserts_and_flattens_newlines() {
        let (mut h, id) = plain(30);
        h.paste("line one\nline two\r\nthree");
        assert_eq!(text(&h, id), "line one line two three");
        assert_eq!(h.messages.len(), 1);
        h.paste("");
        assert_eq!(h.messages.len(), 1, "an empty paste changes nothing");
    }

    #[test]
    fn enter_esc_tab_and_friends_are_not_consumed() {
        let (mut h, id) = field(10, LineInput::new().on_enter("enter".to_owned()));
        h.type_text("a");
        let result = |h: &mut Harness<String>, key: Key| {
            let before = h.ui.focused();
            h.key(key);
            before
        };
        h.press(KeyCode::Enter);
        assert_eq!(h.messages, ["enter"]);
        for code in [
            KeyCode::Esc,
            KeyCode::Tab,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::F(2),
        ] {
            result(&mut h, Key::plain(code));
        }
        h.key(Key::ctrl(KeyCode::Char('f')));
        h.key(Key::alt(KeyCode::Char('x')));
        assert_eq!(text(&h, id), "a");
        assert_eq!(h.messages, ["enter"]);
    }

    #[test]
    fn enter_and_esc_reach_the_parent() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (mut h, _) = plain(10);
        let log = seen.clone();
        h.ui.set_fallback(move |event, _| {
            if let InputEvent::Key(k) = event {
                log.borrow_mut().push(k.code);
            }
            EventResult::Handled
        });
        h.press(KeyCode::Enter);
        h.press(KeyCode::Esc);
        h.type_text("q");
        assert_eq!(*seen.borrow(), [KeyCode::Enter, KeyCode::Esc]);
    }

    #[test]
    fn long_text_scrolls_to_keep_the_cursor_visible() {
        let (mut h, id) = plain(6);
        h.type_text("0123456789");
        assert_eq!(h.lines()[0], "56789");
        assert_eq!(input(&h, id).scroll(), 5);
        assert_eq!(h.tb.cursor(), Some((5, 0)));
        h.press(KeyCode::Home);
        assert_eq!(h.lines()[0], "012345");
        assert_eq!(h.tb.cursor(), Some((0, 0)));
        // Moving right past the edge scrolls by one cell at a time.
        for _ in 0..6 {
            h.press(KeyCode::Right);
        }
        assert_eq!(h.lines()[0], "123456");
        assert_eq!(h.tb.cursor(), Some((5, 0)));
        // Shrinking the text pulls the scroll back.
        h.press(KeyCode::End);
        for _ in 0..8 {
            h.press(KeyCode::Backspace);
        }
        assert_eq!(input(&h, id).scroll(), 0);
        assert_eq!(h.lines()[0], "01");
    }

    #[test]
    fn wide_characters_and_clusters_move_and_delete_as_a_unit() {
        let (mut h, id) = plain(12);
        h.paste("a世e\u{301}🇩🇪b");
        h.press(KeyCode::Home);
        h.press(KeyCode::Right); // after a
        h.press(KeyCode::Right); // after 世 (2 cells)
        assert_eq!(h.tb.cursor(), Some((3, 0)));
        h.press(KeyCode::Right); // after e + combining accent
        assert_eq!(h.tb.cursor(), Some((4, 0)));
        h.press(KeyCode::Backspace);
        assert_eq!(text(&h, id), "a世🇩🇪b");
        h.press(KeyCode::Right); // the flag is one cluster, two cells
        assert_eq!(h.tb.cursor(), Some((5, 0)));
        h.press(KeyCode::Left);
        h.press(KeyCode::Delete);
        assert_eq!(text(&h, id), "a世b");
    }

    #[test]
    fn wide_character_cut_by_the_left_edge_shows_a_blank() {
        let (mut h, _) = plain(4);
        h.paste("世世世");
        // Six cells of text, field is four wide: the cursor is at cell 6, scroll 3.
        let line = h.tb.line(0);
        assert_eq!(line, " 世", "{line:?}"); // the first visible half is blank, then one wide char
        assert_eq!(h.tb.cell(0, 0).unwrap().grapheme(), " ");
    }

    #[test]
    fn mouse_click_places_the_cursor() {
        let (mut h, id) = plain(20);
        h.paste("hello 世界!");
        h.click(3, 0);
        assert_eq!(input(&h, id).buffer().cursor(), 3);
        // Either cell of a wide character yields its start; beyond the text yields the end.
        h.click(7, 0);
        assert_eq!(input(&h, id).buffer().cursor(), 6);
        h.click(19, 0);
        assert_eq!(input(&h, id).buffer().cursor(), 9);
        assert!(input(&h, id).buffer().selection_range().is_none());
    }

    #[test]
    fn mouse_drag_selects_even_outside_the_field() {
        let (mut h, id) = plain(20);
        h.paste("hello world");
        h.mouse_down(2, 0);
        h.mouse_drag(7, 0);
        assert_eq!(
            input(&h, id).buffer().selected_text().as_deref(),
            Some("llo w")
        );
        h.mouse_drag(0, 1); // pointer left the field: the capture keeps it working
        assert_eq!(
            input(&h, id).buffer().selected_text().as_deref(),
            Some("he")
        );
        h.mouse_up(0, 1);
        assert_eq!(
            input(&h, id).buffer().selected_text().as_deref(),
            Some("he")
        );
    }

    #[test]
    fn double_click_selects_the_word() {
        let (mut h, id) = plain(30);
        h.paste("foo_bar  baz!");
        h.click(2, 0);
        h.click_after(2, 0, 50);
        assert_eq!(
            input(&h, id).buffer().selected_text().as_deref(),
            Some("foo_bar")
        );
        // Too slow: just a click.
        h.click_after(10, 0, 2 * DOUBLE_CLICK_WINDOW.as_millis() as u64);
        assert!(input(&h, id).buffer().selection_range().is_none());
        // On the blanks and on punctuation.
        h.click_after(8, 0, 1000);
        h.click_after(8, 0, 50);
        assert_eq!(
            input(&h, id).buffer().selected_text().as_deref(),
            Some("  ")
        );
        h.click_after(12, 0, 1000);
        h.click_after(12, 0, 50);
        assert_eq!(input(&h, id).buffer().selected_text().as_deref(), Some("!"));
    }

    #[test]
    fn select_all_on_focus_uses_the_focus_hook() {
        let mut h = Harness::<String>::new(10, 2);
        let a =
            h.ui.add(Input::with_text("first").select_all_on_focus(true));
        let b =
            h.ui.add(Input::with_text("second").select_all_on_focus(true));
        let root = h.ui.add(
            HSplit::new()
                .child(a, Dimension::fixed(1))
                .child(b, Dimension::fixed(1)),
        );
        h.ui.set_root(root);
        h.draw();
        assert_eq!(
            input(&h, a).buffer().selected_text().as_deref(),
            Some("first")
        );
        assert!(input(&h, b).buffer().selection_range().is_none());
        h.press(KeyCode::Tab);
        assert_eq!(
            input(&h, b).buffer().selected_text().as_deref(),
            Some("second")
        );
    }

    #[test]
    fn set_text_replaces_flattens_and_does_not_notify() {
        let (mut h, id) = plain(20);
        h.type_text("zzz");
        h.messages.clear();
        h.ui.get_mut::<Input>(id).unwrap().set_text("a\nb");
        h.draw();
        assert_eq!(text(&h, id), "a b");
        assert!(h.messages.is_empty());
        assert_eq!(h.tb.cursor(), Some((3, 0)));
    }
}
