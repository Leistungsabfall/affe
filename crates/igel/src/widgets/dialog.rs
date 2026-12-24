//! [`Dialog`]: a framed, titled dialog with a body and a row of buttons.

use crate::buffer::{Buffer, Rect};
use crate::key::{Key, KeyCode};
use crate::layout::{Axis, Dimension};
use crate::ui::Ui;
use crate::widget::{
    EventCtx, EventResult, FloatFocus, FloatOptions, InputEvent, LayoutQuery, RenderCtx, Widget,
    WidgetId,
};

use super::frame::draw_border;
use super::{Button, Label, draw_shadow, shadow_rects, to_u16, width_u16};

type CloseCallback<M> = Box<dyn FnMut(&mut EventCtx<'_, M>)>;

/// A modal dialog: a [`Frame`](super::Frame)-style border with the title, a body widget and a row
/// of buttons (the layout of the Python `Dialog`/`ClosableDialog`).
///
/// ```text
/// ┌───| Title |───┐
/// │                │   one blank row, then the body (one cell of padding left and right)
/// │  body…         │
/// │                │   blank
/// │ <Yes> <No>     │   the buttons, centred, one cell apart
/// │                │   blank
/// └────────────────┘▒  shadow (`shadow` style) one cell right of and below the dialog, if
///  ▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒▒   it fits on the screen
/// ```
///
/// Without buttons the body fills the frame directly.
///
/// # Opening, modality and focus
///
/// Open it as a float with [`FloatOptions::dialog`] (or [`Dialog::float_options`]): it is
/// *modal*, so Tab cycles only inside it, keys never reach the layers below, clicks outside it
/// (also on its shadow) do nothing, and closing it hands the focus back to the widget that had it
/// when the dialog opened.
///
/// **Initial focus rule:** the first focusable widget in document order (the body, if it is
/// focusable, then the buttons from first to last) is focused, which for a plain label body is the
/// **first button**. [`Dialog::initial_focus`] picks another widget.
///
/// # Keys
///
/// - **Esc** closes the dialog (`close_enclosing_float`) after running the optional
///   [`Dialog::on_close`] callback. [`Dialog::closable`]`(false)` turns this off.
/// - **Left / Right** move the focus between the buttons, wrapping around (only while a button is
///   focused; a focused body keeps its own Left/Right).
/// - **Tab / Shift+Tab** are the `Ui`'s modal Tab cycling: through the body's focusable widgets and
///   the buttons, wrapping.
///
/// Buttons that should dismiss the dialog are built with
/// [`Button::closes_float`](super::Button::closes_float).
///
/// # Styling
///
/// Everything inside draws in the `dialog.body` context ([`Widget::style_context`]), so the default
/// stylesheet's `dialog.body text-area` rule colours input fields in a dialog. The title uses
/// `frame.label` (bold white in the default sheet, rule `dialog frame.label`), the shadow `shadow`.
pub struct Dialog<M = ()> {
    title: String,
    body: WidgetId,
    buttons: Vec<WidgetId>,
    /// `body` followed by the buttons.
    kids: Vec<WidgetId>,
    close_on_esc: bool,
    on_close: Option<CloseCallback<M>>,
    initial_focus: Option<WidgetId>,
}

impl<M> Dialog<M> {
    /// A dialog with `title`, the `body` widget and the given `buttons` (already in the `Ui`).
    pub fn new(title: &str, body: WidgetId, buttons: Vec<WidgetId>) -> Dialog<M> {
        let mut kids = vec![body];
        kids.extend(buttons.iter().copied());
        Dialog {
            title: title.to_owned(),
            body,
            buttons,
            kids,
            close_on_esc: true,
            on_close: None,
            initial_focus: None,
        }
    }

    /// Sets a callback run when Esc closes the dialog (it can [`emit`](EventCtx::emit) a message).
    #[must_use]
    pub fn on_close(mut self, f: impl FnMut(&mut EventCtx<'_, M>) + 'static) -> Dialog<M> {
        self.on_close = Some(Box::new(f));
        self
    }

    /// Whether Esc closes the dialog (default `true`).
    #[must_use]
    pub fn closable(mut self, closable: bool) -> Dialog<M> {
        self.close_on_esc = closable;
        self
    }

    /// Focuses `id` (a focusable widget inside the dialog) when the dialog is opened with
    /// [`Dialog::float_options`], instead of the first focusable widget.
    #[must_use]
    pub fn initial_focus(mut self, id: WidgetId) -> Dialog<M> {
        self.initial_focus = Some(id);
        self
    }

    /// Changes the title.
    pub fn set_title(&mut self, title: &str) {
        self.title = title.to_owned();
    }

    /// The title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The body widget.
    pub fn body(&self) -> WidgetId {
        self.body
    }

    /// The buttons, in order.
    pub fn buttons(&self) -> &[WidgetId] {
        &self.buttons
    }

    /// The options to open the dialog with: [`FloatOptions::dialog`] (modal, centred) focusing
    /// the [`initial focus`](Dialog::initial_focus) if one was set.
    pub fn float_options(&self) -> FloatOptions {
        match self.initial_focus {
            Some(id) => FloatOptions::dialog().with_focus(FloatFocus::Widget(id)),
            None => FloatOptions::dialog(),
        }
    }

    /// The width of the button row (buttons one cell apart), given each button's width.
    fn button_row_width(&self, query: &dyn LayoutQuery) -> u16 {
        let widths: u16 = self
            .buttons
            .iter()
            .map(|&b| query.dimension(b, Axis::Horizontal, 1).preferred)
            .fold(0, u16::saturating_add);
        widths.saturating_add(to_u16(self.buttons.len().saturating_sub(1)))
    }

    /// The rectangles of the body and of the button row's cells inside `area`.
    fn places(&self, area: Rect, query: &dyn LayoutQuery) -> (Rect, Vec<(WidgetId, Rect)>) {
        let inner = area.inset(1);
        if self.buttons.is_empty() {
            return (inner, Vec::new());
        }
        let body = Rect::new(
            inner.x.saturating_add(1),
            inner.y.saturating_add(1),
            inner.width.saturating_sub(2),
            inner.height.saturating_sub(4),
        );
        // The buttons sit in the middle row of a three-row box at the bottom.
        let y = to_u16(inner.bottom().saturating_sub(2) as usize).max(inner.y);
        let total = self.button_row_width(query);
        let mut x = inner.x + inner.width.saturating_sub(total) / 2;
        let mut cells = Vec::new();
        for &b in &self.buttons {
            let w = query.dimension(b, Axis::Horizontal, 1).preferred;
            let room = (inner.right().saturating_sub(u32::from(x))).min(u32::from(w)) as u16;
            cells.push((b, Rect::new(x, y, room, 1).intersection(inner)));
            x = x.saturating_add(w).saturating_add(1);
        }
        (body, cells)
    }

    fn move_between_buttons(&self, forward: bool, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let n = self.buttons.len();
        let current = ctx
            .focused_widget()
            .and_then(|f| self.buttons.iter().position(|&b| b == f));
        let Some(i) = current else {
            return EventResult::Ignored;
        };
        let next = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        ctx.focus(self.buttons[next]);
        EventResult::Handled
    }
}

impl<M: 'static> Widget<M> for Dialog<M> {
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &mut RenderCtx<'_>) {
        let body = ctx.style("class:frame class:dialog.body");
        buf.fill(area, body);
        let border = ctx.style("class:frame class:dialog.body class:frame.border");
        let label = ctx.style("class:frame class:dialog.body class:frame.label");
        draw_border(buf, area, &self.title, border, label);

        // The shadow lies outside our area; it still blocks the mouse (the dialog is modal).
        let shadows = shadow_rects(area, ctx.screen());
        draw_shadow(buf, &shadows, ctx.style("class:shadow"));
        for r in shadows {
            ctx.add_hit_rect(r);
        }
    }

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let InputEvent::Key(key) = event else {
            return EventResult::Ignored;
        };
        if *key == Key::plain(KeyCode::Esc) && self.close_on_esc {
            if let Some(f) = &mut self.on_close {
                f(ctx);
            }
            ctx.close_enclosing_float();
            return EventResult::Handled;
        }
        if self.buttons.len() > 1 {
            if *key == Key::plain(KeyCode::Left) {
                return self.move_between_buttons(false, ctx);
            }
            if *key == Key::plain(KeyCode::Right) {
                return self.move_between_buttons(true, ctx);
            }
        }
        EventResult::Ignored
    }

    fn style_context(&self) -> Option<&str> {
        Some("dialog.body")
    }

    fn dimension(&self, axis: Axis, cross: u16, query: &dyn LayoutQuery) -> Dimension {
        let title_w = if self.title.is_empty() {
            0
        } else {
            width_u16(&self.title).saturating_add(4)
        };
        let has_buttons = !self.buttons.is_empty();
        let pad = if has_buttons { 2 } else { 0 };
        let size = match axis {
            Axis::Horizontal => {
                let body = query
                    .dimension(self.body, Axis::Horizontal, cross)
                    .preferred
                    .saturating_add(pad);
                body.max(self.button_row_width(query)).max(title_w)
            }
            Axis::Vertical => {
                let width = cross.saturating_sub(2 + pad);
                let body = query.dimension(self.body, Axis::Vertical, width).preferred;
                // Padding above the body, a blank row, the buttons, a blank row.
                body.saturating_add(if has_buttons { 4 } else { 0 })
            }
        };
        Dimension::fixed(size.saturating_add(2))
    }

    fn children(&self) -> &[WidgetId] {
        &self.kids
    }

    fn layout(&self, area: Rect, query: &dyn LayoutQuery, out: &mut Vec<(WidgetId, Rect)>) {
        let (body, buttons) = self.places(area, query);
        if query.is_visible(self.body) {
            out.push((self.body, body));
        }
        for (id, rect) in buttons {
            if query.is_visible(id) {
                out.push((id, rect));
            }
        }
    }
}

/// Builds and opens a simple message dialog: `text` (multi-line) over a row of buttons.
///
/// Each `(caption, message)` pair becomes a [`Button`] that emits `message` (if any) and closes the
/// dialog; an empty list gives a single `OK` button. The dialog is modal, the first button is
/// focused, Esc closes it, and its widgets are removed from the `Ui` when it closes. Returns the
/// dialog's id (the float root).
///
/// ```
/// use igel::Ui;
/// use igel::widgets::open_message_dialog;
///
/// let mut ui: Ui<&'static str> = Ui::new();
/// let dialog = open_message_dialog(
///     &mut ui,
///     "Unsaved changes",
///     "Save before exiting?",
///     &[("Go back", None), ("Save & Exit", Some("save-exit"))],
/// );
/// assert!(ui.is_float_open(dialog));
/// ```
pub fn open_message_dialog<M: Clone + 'static>(
    ui: &mut Ui<M>,
    title: &str,
    text: &str,
    buttons: &[(&str, Option<M>)],
) -> WidgetId {
    let body = ui.add(Label::new(text));
    let mut ids = Vec::new();
    for (caption, message) in buttons {
        let mut button = Button::new(caption).closes_float();
        if let Some(message) = message {
            button = button.on_press(message.clone());
        }
        ids.push(ui.add(button));
    }
    if ids.is_empty() {
        ids.push(ui.add(Button::<M>::new("OK").closes_float()));
    }
    let dialog = Dialog::<M>::new(title, body, ids);
    let options = dialog.float_options().disposing();
    let id = ui.add(dialog);
    ui.open_float(id, options);
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Style;
    use crate::widget::HSplit;
    use crate::widgets::testutil::Harness;
    use crate::widgets::{Checkbox, LineInput};

    /// A base layer with a focusable checkbox and a label, on a 40x12 screen.
    fn base() -> (Harness<String>, WidgetId) {
        let mut h = Harness::new(40, 12);
        let check =
            h.ui.add(Checkbox::new("base").on_toggle(|on| format!("base={on}")));
        let text =
            h.ui.add(Label::new(&"the base layer text goes here\n".repeat(12)));
        let root = h.ui.add(
            HSplit::new()
                .child(check, Dimension::fixed(1))
                .child(text, Dimension::fill()),
        );
        h.ui.set_root(root);
        h.draw();
        (h, check)
    }

    fn two_buttons(h: &mut Harness<String>) -> (WidgetId, WidgetId, WidgetId) {
        let body =
            h.ui.add(Label::new("Save before exiting?\nChanges will be lost."));
        let yes = h.ui.add(
            Button::new("Save")
                .on_press("save".to_owned())
                .closes_float(),
        );
        let no = h.ui.add(
            Button::new("Discard")
                .on_press("discard".to_owned())
                .closes_float(),
        );
        let dialog = h.ui.add(
            Dialog::new("Exit", body, vec![yes, no]).on_close(|ctx| ctx.emit("closed".to_owned())),
        );
        (dialog, yes, no)
    }

    #[test]
    fn dialog_snapshot_with_shadow() {
        let (mut h, _) = base();
        let (dialog, _, _) = two_buttons(&mut h);
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.draw();
        insta::assert_snapshot!(h.snapshot());
    }

    #[test]
    fn dialog_is_sized_to_content_and_centred() {
        let (mut h, _) = base();
        let (dialog, _, _) = two_buttons(&mut h);
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.draw();
        let rect = h.ui.float_rect(dialog).unwrap();
        // 21 wide body + 2 padding + 2 border; 2 body rows + 4 + 2 border.
        assert_eq!((rect.width, rect.height), (25, 8));
        assert_eq!((rect.x, rect.y), ((40 - 25) / 2, (12 - 8) / 2));
        assert_eq!(
            h.tb.style_at(rect.x + rect.width, rect.y + 2).bg,
            h.ui.stylesheet().style_for_class("shadow").bg
        );
    }

    #[test]
    fn first_button_is_focused_and_left_right_wrap() {
        let (mut h, _) = base();
        let (dialog, yes, no) = two_buttons(&mut h);
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.draw();
        assert_eq!(h.ui.focused(), Some(yes));
        h.press(KeyCode::Right);
        assert_eq!(h.ui.focused(), Some(no));
        h.press(KeyCode::Right);
        assert_eq!(h.ui.focused(), Some(yes), "wraps to the first button");
        h.press(KeyCode::Left);
        assert_eq!(h.ui.focused(), Some(no), "wraps to the last button");
        h.press(KeyCode::Tab);
        assert_eq!(h.ui.focused(), Some(yes));
        h.press(KeyCode::BackTab);
        assert_eq!(h.ui.focused(), Some(no));
    }

    #[test]
    fn esc_runs_the_callback_closes_and_restores_focus() {
        let (mut h, check) = base();
        let (dialog, _, _) = two_buttons(&mut h);
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.draw();
        h.press(KeyCode::Esc);
        assert_eq!(h.messages, ["closed"]);
        assert!(!h.ui.is_float_open(dialog));
        assert_eq!(h.ui.focused(), Some(check));
        assert!(h.text().lines().all(|l| !l.contains("Exit")));
    }

    #[test]
    fn esc_does_nothing_when_not_closable() {
        let (mut h, _) = base();
        let body = h.ui.add(Label::new("x"));
        let ok = h.ui.add(Button::new("OK").closes_float());
        let dialog =
            h.ui.add(Dialog::<String>::new("T", body, vec![ok]).closable(false));
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.press(KeyCode::Esc);
        assert!(h.ui.is_float_open(dialog));
    }

    #[test]
    fn dialog_is_modal_for_keys_and_mouse() {
        let (mut h, check) = base();
        let (dialog, _, _) = two_buttons(&mut h);
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.draw();
        let rect = h.ui.float_rect(dialog).unwrap();
        h.key(Key::char('x'));
        h.press(KeyCode::Up);
        // A click on the base checkbox, on empty base text and on the shadow does nothing.
        h.click(1, 0);
        h.click(2, 5);
        h.click(rect.x + rect.width, rect.y + 3);
        h.click(rect.x + 3, rect.y + rect.height);
        assert!(h.messages.is_empty(), "{:?}", h.messages);
        assert!(h.ui.is_float_open(dialog));
        assert_ne!(h.ui.focused(), Some(check));
        // Space activates the focused *dialog* button, not the base checkbox.
        h.key(Key::char(' '));
        assert_eq!(h.messages, ["save"]);
        assert!(!h.ui.is_float_open(dialog));
        assert_eq!(h.ui.focused(), Some(check));
    }

    #[test]
    fn button_click_closes_and_emits() {
        let (mut h, _) = base();
        let (dialog, _, no) = two_buttons(&mut h);
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.draw();
        let r = h.ui.rect(no);
        h.click(r.x + 2, r.y);
        assert_eq!(h.messages, ["discard"]);
        assert!(!h.ui.is_float_open(dialog));
    }

    #[test]
    fn focusable_body_gets_the_initial_focus_and_keeps_left_right() {
        let (mut h, _) = base();
        let field = h.ui.add(LineInput::<String>::with_text("abc").width(12));
        let ok = h.ui.add(Button::new("OK").closes_float());
        let cancel = h.ui.add(Button::new("Cancel").closes_float());
        let dialog = h.ui.add(Dialog::new("Name", field, vec![ok, cancel]));
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.draw();
        assert_eq!(h.ui.focused(), Some(field));
        h.press(KeyCode::Left);
        assert_eq!(
            h.ui.get::<LineInput<String>>(field)
                .unwrap()
                .buffer()
                .cursor(),
            2
        );
        assert_eq!(h.ui.focused(), Some(field));
        h.press(KeyCode::Tab);
        assert_eq!(h.ui.focused(), Some(ok));
        h.press(KeyCode::Tab);
        h.press(KeyCode::Tab);
        assert_eq!(h.ui.focused(), Some(field));
        // The input inside the dialog uses the dialog's text-area colours.
        let r = h.ui.rect(field);
        assert_eq!(
            h.tb.style_at(r.x, r.y).bg,
            Style::parse("bg:#333").unwrap().bg
        );
        h.draw();
        insta::assert_snapshot!("input_dialog", h.snapshot());
    }

    #[test]
    fn initial_focus_can_be_chosen() {
        let (mut h, _) = base();
        let body = h.ui.add(Label::new("x"));
        let a = h.ui.add(Button::<String>::new("A"));
        let b = h.ui.add(Button::<String>::new("B"));
        let dialog = Dialog::<String>::new("T", body, vec![a, b]).initial_focus(b);
        let options = dialog.float_options();
        let dialog = h.ui.add(dialog);
        h.ui.open_float(dialog, options);
        assert_eq!(h.ui.focused(), Some(b));
    }

    #[test]
    fn dialog_without_buttons_and_tiny_screens() {
        let mut h = Harness::<String>::new(10, 4);
        let body = h.ui.add(Label::new("a long body that does not fit"));
        let dialog = h.ui.add(Dialog::<String>::new("A title", body, vec![]));
        let base = h.ui.add(Label::new(""));
        h.ui.set_root(base);
        h.ui.open_float(dialog, FloatOptions::dialog());
        h.draw();
        let rect = h.ui.float_rect(dialog).unwrap();
        assert_eq!((rect.width, rect.height), (10, 3));
        h.resize(3, 2);
        h.resize(1, 1);
    }

    #[test]
    fn message_dialog_helper_opens_focuses_and_disposes() {
        let (mut h, check) = base();
        let dialog = open_message_dialog(
            &mut h.ui,
            "Error",
            "Something failed.",
            &[("Close", Some("closed".to_owned()))],
        );
        h.draw();
        assert!(h.ui.has_modal());
        insta::assert_snapshot!("message_dialog", h.snapshot());
        h.press(KeyCode::Enter);
        assert_eq!(h.messages, ["closed"]);
        assert!(!h.ui.contains(dialog), "its widgets are removed");
        assert_eq!(h.ui.focused(), Some(check));

        // No buttons: a lone OK that closes the dialog; Esc closes it too.
        let dialog = open_message_dialog::<String>(&mut h.ui, "Note", "Hi", &[]);
        h.press(KeyCode::Esc);
        assert!(!h.ui.contains(dialog));
    }
}
