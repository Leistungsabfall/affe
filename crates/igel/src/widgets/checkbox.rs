//! [`Checkbox`]: a `[x]`/`[ ]` toggle with a label.

use crate::buffer::{Buffer, Rect};
use crate::key::KeyCode;
use crate::layout::{Axis, Dimension};
use crate::mouse::{MouseButton, MouseKind};
use crate::widget::{EventCtx, EventResult, InputEvent, LayoutQuery, RenderCtx, Widget};

use super::{put, width_u16};

type OnToggle<M> = Box<dyn Fn(bool) -> M>;

/// A checkbox drawn as `[*]Label` / `[ ]Label` (the label follows the bracket directly, as in the
/// patched prompt_toolkit checkbox of the Python editor; start the label with a space for air).
///
/// - **Toggling:** Space, Enter, or a click (on release, like [`Button`](super::Button)).
/// - **Reading and writing:** [`Checkbox::checked`] and [`Checkbox::set_checked`] (the latter does
///   not notify).
/// - **Message:** [`Checkbox::on_toggle`] sets a function from the new state to the message
///   emitted on every user toggle.
/// - **Style classes:** `checkbox` / `checkbox.focused`. While focused the terminal cursor sits
///   inside the brackets.
pub struct Checkbox<M = ()> {
    label: String,
    checked: bool,
    on_toggle: Option<OnToggle<M>>,
}

impl<M> Checkbox<M> {
    /// An unchecked checkbox with the given label.
    pub fn new(label: &str) -> Checkbox<M> {
        Checkbox {
            label: label.to_owned(),
            checked: false,
            on_toggle: None,
        }
    }

    /// Starts checked or unchecked.
    #[must_use]
    pub fn with_checked(mut self, checked: bool) -> Checkbox<M> {
        self.checked = checked;
        self
    }

    /// Sets the function producing the message emitted when the user toggles the box.
    #[must_use]
    pub fn on_toggle(mut self, f: impl Fn(bool) -> M + 'static) -> Checkbox<M> {
        self.on_toggle = Some(Box::new(f));
        self
    }

    /// Whether the box is checked.
    pub fn checked(&self) -> bool {
        self.checked
    }

    /// Sets the state without emitting a message.
    pub fn set_checked(&mut self, checked: bool) {
        self.checked = checked;
    }

    /// The label.
    pub fn label(&self) -> &str {
        &self.label
    }

    fn toggle(&mut self, ctx: &mut EventCtx<'_, M>) {
        self.checked = !self.checked;
        if let Some(f) = &self.on_toggle {
            ctx.emit(f(self.checked));
        }
    }
}

impl<M: 'static> Widget<M> for Checkbox<M> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let style = ctx.style(if ctx.is_focused() {
            "class:checkbox.focused"
        } else {
            "class:checkbox"
        });
        buf.fill(area, style);
        let mark = if self.checked { "[*]" } else { "[ ]" };
        let x = put(buf, area, area.x, area.y, mark, style);
        put(buf, area, x, area.y, &self.label, style);
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        match event {
            InputEvent::Key(key) if key.mods.is_empty() => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.toggle(ctx);
                    EventResult::Handled
                }
                _ => EventResult::Ignored,
            },
            InputEvent::Mouse(m) => match m.kind {
                MouseKind::Down(MouseButton::Left) => EventResult::Handled,
                MouseKind::Up(MouseButton::Left) => {
                    if ctx.area().contains(m.x, m.y) {
                        self.toggle(ctx);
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
            Axis::Horizontal => Dimension::fixed(width_u16(&self.label).saturating_add(3)),
            Axis::Vertical => Dimension::fixed(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Key;
    use crate::widgets::testutil::Harness;

    fn harness() -> (Harness<String>, crate::widget::WidgetId) {
        let mut h = Harness::new(16, 2);
        let c =
            h.ui.add(Checkbox::new("Match Case").on_toggle(|on| format!("match_case={on}")));
        let row =
            h.ui.add(crate::widget::VSplit::new().child(c, Dimension::fixed(13)));
        let root =
            h.ui.add(crate::widget::HSplit::new().child(row, Dimension::fixed(1)));
        h.ui.set_root(root);
        h.draw();
        (h, c)
    }

    #[test]
    fn checkbox_snapshots() {
        let (mut h, _) = harness();
        insta::assert_snapshot!("unchecked_focused", h.snapshot());
        h.key(Key::char(' '));
        insta::assert_snapshot!("checked_focused", h.snapshot());
    }

    #[test]
    fn space_enter_and_click_toggle_and_report_the_new_state() {
        let (mut h, id) = harness();
        h.key(Key::char(' '));
        h.press(KeyCode::Enter);
        h.click(3, 0);
        assert_eq!(
            h.messages,
            ["match_case=true", "match_case=false", "match_case=true"]
        );
        assert!(h.ui.get::<Checkbox<String>>(id).unwrap().checked());
        assert_eq!(h.lines()[0], "[*]Match Case");
    }

    #[test]
    fn set_checked_does_not_notify_and_other_keys_are_ignored() {
        let (mut h, id) = harness();
        h.ui.get_mut::<Checkbox<String>>(id)
            .unwrap()
            .set_checked(true);
        h.draw();
        assert_eq!(h.lines()[0], "[*]Match Case");
        h.press(KeyCode::Tab);
        h.press(KeyCode::Esc);
        assert!(h.messages.is_empty());
    }

    #[test]
    fn click_released_elsewhere_does_not_toggle() {
        let (mut h, _) = harness();
        h.mouse_down(1, 0);
        h.mouse_up(1, 1);
        assert!(h.messages.is_empty());
    }
}
