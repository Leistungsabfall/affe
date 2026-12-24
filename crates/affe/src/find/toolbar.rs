//! The Find and Replace toolbars (`149165e:src/toolbars/find.py` and `149165e:src/toolbars/replace.py`), built from igel
//! widgets, and their keys (`get_find_and_replace_toolbar_key_bindings`,
//! `walk_through_find_and_replace_toolbar`).
//!
//! ```text
//! ToolbarKeys                                   (key handling, one per application)
//!   └─ HSplit
//!        ├─ Conditional ─ Frame("find-and-replace-toolbar")
//!        │                  └─ VSplit  `Find:    ` [field] <Up (F2)> <Down (F3)> [ ]Match Case <Close (Esc)>
//!        └─ Conditional ─ Frame("find-and-replace-toolbar")
//!                           └─ VSplit  `Replace: ` [field] <Replace (F4)> <Replace All (F5)>
//! ```
//!
//! Each toolbar is a one-row [`Frame`] (three rows with the border) that only takes room while its
//! [`Conditional`] is shown; the find bar is above the replace bar, both below the editor. The
//! fields use the style classes `find-and-replace-textfield` and, while the query matches
//! nothing, `find-and-replace-textfield-no-match`.
//!
//! # Messages
//!
//! The widgets post [`Msg`]s; [`crate::app::AffeApp`] acts on them where it can reach the editor:
//! editing the find field or toggling *Match Case* is [`Msg::FindChanged`], Enter in the find
//! field [`Msg::FindEnter`], the buttons and F2/F3/F4/F5 [`Msg::FindPrev`], [`Msg::FindNext`],
//! [`Msg::Replace`] and [`Msg::ReplaceAll`], Enter in the replace field [`Msg::Replace`], and the
//! Close button and Esc [`Msg::CloseFind`].
//!
//! # Keys (only while a toolbar widget has the focus)
//!
//! [`ToolbarKeys`] sits above both toolbars, so it sees the keys its descendants ignore (the
//! Python bindings are on the toolbars' containers): **Esc** closes the toolbars, **F2** and
//! **F3** go to the previous and next match, **F4** and **F5** replace one and all (only while
//! the replace toolbar is shown; Python also let the find toolbar run them against a hidden
//! replace field). **Tab** and **Shift+Tab** walk through the widgets in the fixed order:
//!
//! - find only: field, Up, Down, Match Case, Close, and around;
//! - with replace: find field, replace field, Up, Down, Match Case, Close, Replace, Replace All,
//!   and around.
//!
//! The order is not the document order, so the container computes it (igel's own Tab order is
//! document order) and moves the focus itself.

use igel::widgets::{Button, Checkbox, Frame, Label, LineInput};
use igel::{
    Axis, Buffer, Conditional, Dimension, EventCtx, EventResult, HSplit, InputEvent, KeyCode,
    LayoutQuery, Modifiers, Rect, RenderCtx, Ui, VSplit, Widget, WidgetId,
};

use crate::app::Msg;
use crate::clipboard::SharedClipboard;

const FIND_LABEL: &str = "Find:    ";
const REPLACE_LABEL: &str = "Replace: ";
/// The style class of both toolbar frames.
const BAR_CLASS: &str = "find-and-replace-toolbar";
const FIELD_CLASS: &str = "find-and-replace-textfield";
const FIELD_NO_MATCH_CLASS: &str = "find-and-replace-textfield-no-match";

/// The widgets of the two toolbars.
#[derive(Debug, Clone, Copy)]
pub struct FindBars {
    /// The container to put into the layout, below the editor.
    pub root: WidgetId,
    /// Shows and hides the find toolbar.
    pub find_bar: WidgetId,
    /// Shows and hides the replace toolbar.
    pub replace_bar: WidgetId,
    /// The query field (a `LineInput<Msg>`).
    pub find_field: WidgetId,
    /// The "Up (F2)" button.
    pub up: WidgetId,
    /// The "Down (F3)" button.
    pub down: WidgetId,
    /// The "Match Case" checkbox (a `Checkbox<Msg>`).
    pub match_case: WidgetId,
    /// The "Close (Esc)" button.
    pub close: WidgetId,
    /// The replacement field (a `LineInput<Msg>`).
    pub replace_field: WidgetId,
    /// The "Replace (F4)" button.
    pub replace: WidgetId,
    /// The "Replace All (F5)" button.
    pub replace_all: WidgetId,
}

/// A one-cell label between two widgets of a toolbar.
fn gap(ui: &mut Ui<Msg>) -> WidgetId {
    ui.add(Label::new(" "))
}

impl FindBars {
    /// Adds the toolbar widgets to `ui` (both hidden). `clipboard` serves Ctrl+C/X/V in the
    /// fields.
    pub fn build(ui: &mut Ui<Msg>, clipboard: &SharedClipboard) -> FindBars {
        // Find toolbar.
        let find_label = ui.add(Label::new(FIND_LABEL));
        let find_field = ui.add(
            LineInput::<Msg>::new()
                .class(FIELD_CLASS)
                .invalid_class(FIELD_NO_MATCH_CLASS)
                .width(1000)
                .with_clipboard(clipboard.clone())
                .on_change(|_| Msg::FindChanged)
                .on_enter(Msg::FindEnter),
        );
        let up = ui.add(Button::new("Up (F2)").on_press(Msg::FindPrev));
        let down = ui.add(Button::new("Down (F3)").on_press(Msg::FindNext));
        let match_case = ui.add(Checkbox::<Msg>::new("Match Case").on_toggle(|_| Msg::FindChanged));
        let close = ui.add(Button::new("Close (Esc)").on_press(Msg::CloseFind));
        let gaps = [gap(ui), gap(ui), gap(ui), gap(ui)];
        let find_row = ui.add(
            VSplit::new()
                .auto(find_label)
                .auto(find_field)
                .auto(gaps[0])
                .auto(up)
                .auto(gaps[1])
                .auto(down)
                .auto(gaps[2])
                .auto(match_case)
                .auto(gaps[3])
                .auto(close),
        );
        let find_frame = ui.add(Frame::new(find_row).class(BAR_CLASS));
        let find_bar = ui.add(Conditional::new(find_frame, false));

        // Replace toolbar.
        let replace_label = ui.add(Label::new(REPLACE_LABEL));
        let replace_field = ui.add(
            LineInput::<Msg>::new()
                .class(FIELD_CLASS)
                .invalid_class(FIELD_NO_MATCH_CLASS)
                .width(1000)
                .with_clipboard(clipboard.clone())
                .on_enter(Msg::Replace),
        );
        let replace = ui.add(Button::new("Replace (F4)").on_press(Msg::Replace));
        let replace_all = ui.add(Button::new("Replace All (F5)").on_press(Msg::ReplaceAll));
        let gaps = [gap(ui), gap(ui)];
        let replace_row = ui.add(
            VSplit::new()
                .auto(replace_label)
                .auto(replace_field)
                .auto(gaps[0])
                .auto(replace)
                .auto(gaps[1])
                .auto(replace_all),
        );
        let replace_frame = ui.add(Frame::new(replace_row).class(BAR_CLASS));
        let replace_bar = ui.add(Conditional::new(replace_frame, false));

        let stack = ui.add(HSplit::new().auto(find_bar).auto(replace_bar));
        let orders = TabOrders {
            find_only: vec![find_field, up, down, match_case, close],
            with_replace: vec![
                find_field,
                replace_field,
                up,
                down,
                match_case,
                close,
                replace,
                replace_all,
            ],
        };
        let root = ui.add(ToolbarKeys::new(stack, orders));
        FindBars {
            root,
            find_bar,
            replace_bar,
            find_field,
            up,
            down,
            match_case,
            close,
            replace_field,
            replace,
            replace_all,
        }
    }
}

/// The key handling of the toolbars (see the module docs).
pub struct ToolbarKeys {
    child: [WidgetId; 1],
    orders: TabOrders,
    replace_visible: bool,
}

/// The two Tab orders (see the module docs).
struct TabOrders {
    find_only: Vec<WidgetId>,
    with_replace: Vec<WidgetId>,
}

impl ToolbarKeys {
    fn new(child: WidgetId, orders: TabOrders) -> ToolbarKeys {
        ToolbarKeys {
            child: [child],
            orders,
            replace_visible: false,
        }
    }

    /// Tells the key handling whether the replace toolbar is shown (it changes the Tab order and
    /// enables F4 and F5).
    pub fn set_replace_visible(&mut self, visible: bool) {
        self.replace_visible = visible;
    }

    /// Moves the focus one step along the Tab order from the focused toolbar widget.
    fn walk(&self, ctx: &mut EventCtx<'_, Msg>, forward: bool) -> EventResult {
        let order = if self.replace_visible {
            &self.orders.with_replace
        } else {
            &self.orders.find_only
        };
        let Some(at) = ctx
            .focused_widget()
            .and_then(|f| order.iter().position(|&id| id == f))
        else {
            return EventResult::Ignored;
        };
        let n = order.len();
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        ctx.focus(order[next]);
        EventResult::Handled
    }
}

impl Widget<Msg> for ToolbarKeys {
    fn render(&mut self, _area: Rect, _buf: &mut Buffer, _ctx: &mut RenderCtx<'_>) {}

    fn handle_event(&mut self, event: &InputEvent, ctx: &mut EventCtx<'_, Msg>) -> EventResult {
        let InputEvent::Key(key) = event else {
            return EventResult::Ignored;
        };
        let post = |ctx: &mut EventCtx<'_, Msg>, message| {
            ctx.emit(message);
            EventResult::Handled
        };
        match (key.code, key.mods) {
            (KeyCode::Esc, Modifiers::NONE) => post(ctx, Msg::CloseFind),
            (KeyCode::F(2), Modifiers::NONE) => post(ctx, Msg::FindPrev),
            (KeyCode::F(3), Modifiers::NONE) => post(ctx, Msg::FindNext),
            (KeyCode::F(4), Modifiers::NONE) if self.replace_visible => post(ctx, Msg::Replace),
            (KeyCode::F(5), Modifiers::NONE) if self.replace_visible => post(ctx, Msg::ReplaceAll),
            (KeyCode::Tab, Modifiers::NONE) => self.walk(ctx, true),
            (KeyCode::BackTab, m) if m == Modifiers::NONE || m == Modifiers::SHIFT => {
                self.walk(ctx, false)
            }
            _ => EventResult::Ignored,
        }
    }

    fn dimension(&self, axis: Axis, cross: u16, query: &dyn LayoutQuery) -> Dimension {
        query.dimension(self.child[0], axis, cross)
    }

    fn children(&self) -> &[WidgetId] {
        &self.child
    }
}
