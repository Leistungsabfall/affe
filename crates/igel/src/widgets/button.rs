//! [`Button`]: a one-line push button.

use crate::buffer::{Buffer, Rect};
use crate::key::KeyCode;
use crate::layout::{Axis, Dimension};
use crate::mouse::{MouseButton, MouseKind};
use crate::widget::{EventCtx, EventResult, InputEvent, LayoutQuery, RenderCtx, Widget};

use super::{put, width_u16};

/// A push button drawn as `<Text>`, exactly as the vendored prompt_toolkit button of the Python
/// editor (its width is `2 + text width`; put spaces in the text for air).
///
/// - **Activation:** Enter, Space, or a mouse click (the press is captured and the button fires
///   on *release*, only if the pointer is still over it).
/// - **Effect:** it [`emit`](EventCtx::emit)s the message given with [`Button::on_press`] (if
///   any) and, with [`Button::closes_float`], closes the float it is in (the buttons of a
///   [`Dialog`](super::Dialog)).
/// - **Style classes:** `button` / `button.focused` for the whole button, `button.arrow` for the
///   angle brackets and `button.text` for the caption. While focused it shows the terminal
///   cursor after the `<`, as the Python widget does.
/// - **Keys left alone:** Tab, Esc, Left, Right (a `Dialog` moves the focus between its buttons
///   with Left/Right).
pub struct Button<M = ()> {
    text: String,
    message: Option<M>,
    closes: bool,
}

impl<M> Button<M> {
    /// A button with the caption `text`.
    pub fn new(text: &str) -> Button<M> {
        Button {
            text: text.to_owned(),
            message: None,
            closes: false,
        }
    }

    /// Sets the message emitted when the button is activated.
    #[must_use]
    pub fn on_press(mut self, message: M) -> Button<M> {
        self.message = Some(message);
        self
    }

    /// Makes activation also close the float the button is in.
    #[must_use]
    pub fn closes_float(mut self) -> Button<M> {
        self.closes = true;
        self
    }

    /// The caption.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Changes the caption (the button's width follows).
    pub fn set_text(&mut self, text: &str) {
        self.text = text.to_owned();
    }

    fn width(&self) -> u16 {
        width_u16(&self.text).saturating_add(2)
    }
}

impl<M: Clone> Button<M> {
    fn activate(&self, ctx: &mut EventCtx<'_, M>) {
        if let Some(message) = &self.message {
            ctx.emit(message.clone());
        }
        if self.closes {
            ctx.close_enclosing_float();
        }
    }
}

impl<M: Clone + 'static> Widget<M> for Button<M> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let class = if ctx.is_focused() {
            "class:button.focused"
        } else {
            "class:button"
        };
        buf.fill(area, ctx.style(class));
        let arrow = ctx.style(&format!("{class} class:button.arrow"));
        let text = ctx.style(&format!("{class} class:button.text"));
        let x = put(buf, area, area.x, area.y, "<", arrow);
        let x = put(buf, area, x, area.y, &self.text, text);
        put(buf, area, x, area.y, ">", arrow);
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        match event {
            InputEvent::Key(key) if key.mods.is_empty() => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.activate(ctx);
                    EventResult::Handled
                }
                _ => EventResult::Ignored,
            },
            InputEvent::Mouse(m) => match m.kind {
                // Handling the press makes the `Ui` send us the release wherever it happens.
                MouseKind::Down(MouseButton::Left) => EventResult::Handled,
                MouseKind::Up(MouseButton::Left) => {
                    if ctx.area().contains(m.x, m.y) {
                        self.activate(ctx);
                    }
                    EventResult::Handled
                }
                _ => EventResult::Ignored,
            },
            _ => EventResult::Ignored,
        }
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn cursor_position(&self, area: Rect) -> Option<(u16, u16)> {
        Some((area.x.saturating_add(1), area.y))
    }

    fn dimension(&self, axis: Axis, _cross: u16, _query: &dyn LayoutQuery) -> Dimension {
        match axis {
            Axis::Horizontal => Dimension::fixed(self.width()),
            Axis::Vertical => Dimension::fixed(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Key;
    use crate::widgets::testutil::Harness;

    fn harness() -> Harness<String> {
        let mut h = Harness::new(12, 2);
        let b = h.ui.add(Button::new("Save").on_press("saved".to_owned()));
        let row =
            h.ui.add(crate::widget::VSplit::new().child(b, Dimension::fixed(6)));
        let root =
            h.ui.add(crate::widget::HSplit::new().child(row, Dimension::fixed(1)));
        h.ui.set_root(root);
        h.draw();
        h
    }

    #[test]
    fn button_snapshots_unfocused_and_focused() {
        let mut h = Harness::<String>::new(12, 1);
        let ok = h.ui.add(Button::new("OK"));
        let other = h.ui.add(Button::new("Other"));
        let row = h.ui.add(
            crate::widget::VSplit::new()
                .auto(ok)
                .child(other, Dimension::fixed(7)),
        );
        h.ui.set_root(row);
        h.draw();
        insta::assert_snapshot!("focus_on_first", h.snapshot());
        h.press(KeyCode::Tab);
        insta::assert_snapshot!("focus_on_second", h.snapshot());
    }

    #[test]
    fn enter_and_space_activate() {
        let mut h = harness();
        h.press(KeyCode::Enter);
        h.key(Key::char(' '));
        assert_eq!(h.messages, ["saved", "saved"]);
    }

    #[test]
    fn other_keys_are_not_consumed() {
        let mut h = harness();
        for code in [
            KeyCode::Esc,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Char('x'),
        ] {
            h.press(code);
        }
        assert!(h.messages.is_empty());
        // Ctrl+Space is not Space.
        h.key(Key::ctrl(KeyCode::Char(' ')));
        assert!(h.messages.is_empty());
    }

    #[test]
    fn click_activates_on_release_over_the_button() {
        let mut h = harness();
        h.mouse_down(2, 0);
        assert!(h.messages.is_empty(), "nothing fires on press");
        h.mouse_up(2, 0);
        assert_eq!(h.messages, ["saved"]);
    }

    #[test]
    fn releasing_outside_cancels() {
        let mut h = harness();
        h.mouse_down(2, 0);
        h.mouse_up(9, 1);
        assert!(h.messages.is_empty());
    }

    #[test]
    fn shows_the_cursor_after_the_arrow_when_focused() {
        let h = harness();
        assert_eq!(h.tb.cursor(), Some((1, 0)));
    }

    #[test]
    fn width_follows_the_caption() {
        let mut b = Button::<()>::new("世界");
        let q = crate::widgets::testutil::NoQuery;
        assert_eq!(
            Widget::<()>::dimension(&b, Axis::Horizontal, 1, &q).preferred,
            6
        );
        b.set_text("ok");
        assert_eq!(
            Widget::<()>::dimension(&b, Axis::Horizontal, 1, &q).preferred,
            4
        );
    }
}
