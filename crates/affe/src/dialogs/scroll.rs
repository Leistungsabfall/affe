//! The scrollable read-only dialog (`show_scrollable_dialog` of `149165e:src/util/gui_helper.py`).
//!
//! ```text
//! Dialog("Readme")                         the titled outer frame (Esc closes)
//!   └─ Frame                               the inner frame the Python code puts around its body
//!        └─ DismissKeys                    Enter, Space, Backspace close
//!             ├─ ScrollView                the text, read-only, with its scrollbar
//!             └─ Button("Close")           one row below the text, centred
//! ```
//!
//! Like Python (`D(preferred=1000)` for width and height) the dialog asks for far more room than
//! any terminal has, so it fills the whole screen.
//!
//! Keys: the [`ScrollView`] takes Up, Down, PgUp, PgDn, Home and End, the mouse wheel and drags of
//! its scrollbar; Enter, Space and Backspace anywhere in the dialog (also on the button) close it,
//! through [`DismissKeys`], and Esc through the outer [`Dialog`]. Python moves the *cursor* of a
//! read-only text area with Up/Down; the view scrolls by one row instead, which looks the same
//! because the Python text area has no visible cursor.

use igel::widgets::{Button, Dialog, Frame, ScrollView, Span};
use igel::{
    Axis, Buffer, Dimension, EventCtx, EventResult, InputEvent, KeyCode, LayoutQuery, Modifiers,
    Rect, RenderCtx, Ui, Widget, WidgetId,
};

/// The size the text asks for (Python `D(preferred=1000)`), clamped to the screen by the layout.
const PREFERRED: u16 = 1000;

/// Blank cells between the inner frame and the text, so that the text does not touch the border
/// (the editor leaves a gap before its text too).
const TEXT_INDENT: u16 = 1;

/// Closes the dialog on the keys the scroll view and the button leave alone: Enter, Space and
/// Backspace (the Python bindings `Keys.Enter`, `'space'` and `Keys.Backspace` on the frame).
///
/// It also lays out its two children: the text above, the button centred on the last row.
pub struct DismissKeys {
    children: [WidgetId; 2],
}

impl DismissKeys {
    /// A container of the `text` view and the `button` below it.
    pub fn new(text: WidgetId, button: WidgetId) -> DismissKeys {
        DismissKeys {
            children: [text, button],
        }
    }
}

impl<M: 'static> Widget<M> for DismissKeys {
    /// Draws nothing: the children do.
    fn render(&mut self, _area: Rect, _buf: &mut Buffer, _ctx: &mut RenderCtx<'_>) {}

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, M>) -> EventResult {
        let InputEvent::Key(key) = event else {
            return EventResult::Ignored;
        };
        let closes = key.mods == Modifiers::NONE
            && matches!(
                key.code,
                KeyCode::Enter | KeyCode::Backspace | KeyCode::Char(' ')
            );
        if !closes {
            return EventResult::Ignored;
        }
        ctx.close_enclosing_float();
        EventResult::Handled
    }

    fn dimension(&self, axis: Axis, cross: u16, query: &dyn LayoutQuery) -> Dimension {
        let [text, button] = self.children;
        match axis {
            Axis::Horizontal => query.dimension(text, axis, cross),
            Axis::Vertical => {
                let text = query.dimension(text, axis, cross);
                let button = query.dimension(button, axis, cross);
                Dimension::new(
                    text.min.saturating_add(button.min),
                    text.preferred.saturating_add(button.preferred),
                    text.max.saturating_add(button.max),
                    text.weight,
                )
            }
        }
    }

    fn children(&self) -> &[WidgetId] {
        &self.children
    }

    fn layout(&self, area: Rect, query: &dyn LayoutQuery, out: &mut Vec<(WidgetId, Rect)>) {
        let [text, button] = self.children;
        let button_height = 1.min(area.height);
        let text_area = Rect::new(area.x, area.y, area.width, area.height - button_height);
        out.push((text, text_area));
        let width = query
            .dimension(button, Axis::Horizontal, 1)
            .preferred
            .min(area.width);
        let x = area.x + (area.width - width) / 2;
        let y = area.y + area.height - button_height;
        out.push((button, Rect::new(x, y, width, button_height)));
    }
}

/// Opens a scrollable read-only dialog and returns its id (the float root). `spans` are the
/// highlighted ranges of `text`, one list per line (empty for plain text). The text view is
/// focused; the dialog is modal, and its widgets are removed from the `Ui` when it closes.
pub fn open<M: Clone + 'static>(
    ui: &mut Ui<M>,
    title: &str,
    text: &str,
    spans: Option<Vec<Vec<Span>>>,
) -> WidgetId {
    let mut view = ScrollView::new(text)
        .preferred_size(PREFERRED, PREFERRED)
        .padding_left(TEXT_INDENT);
    if let Some(spans) = spans {
        view.set_spans(spans);
    }
    let view = ui.add(view);
    let button = ui.add(Button::<M>::new("Close").closes_float());
    let keys = ui.add(DismissKeys::new(view, button));
    let inner = ui.add(Frame::new(keys));
    let dialog = Dialog::<M>::new(title, inner, Vec::new());
    let options = dialog.float_options().disposing();
    let dialog = ui.add(dialog);
    ui.open_float(dialog, options);
    dialog
}
